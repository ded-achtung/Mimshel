//! File reads run outside the X11 event loop. Never run a file to preview it.
use super::*;
use mimshel_core::i18n::{language_from_config, t};
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;

pub(super) fn preview(path: &Path) -> Option<Preview> {
    use rustix::fs::{Mode, OFlags, open};
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    let image = match ext.as_str() {
        "jpg" | "jpeg" | "png" => true,
        "txt" | "md" | "markdown" | "rs" | "toml" | "json" | "log" | "csv" | "ini" | "conf"
        | "yaml" | "yml" => false,
        _ => return None,
    };
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let file = std::fs::File::from(
        open(
            path,
            OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOFOLLOW,
            Mode::empty(),
        )
        .ok()?,
    );
    let meta = file.metadata().ok()?;
    if !meta.is_file() {
        return None;
    }
    let limit = if image { 12 * 1024 * 1024 } else { 8192 };
    if image && meta.len() > limit {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    if image {
        if bytes.len() as u64 > limit {
            return None;
        }
        return mimshel_icons::preview_raster(&bytes, 512).map(Preview::Image);
    }
    if bytes.contains(&0) {
        return None;
    }
    let text = String::from_utf8_lossy(&bytes);
    Some(Preview::Text(text.chars().take(4096).collect()))
}

pub(super) fn places(language: mimshel_core::i18n::Language, pinned: &[String]) -> Vec<Place> {
    let mut places = mimshel_folder::places_lang(language.resolve());
    let at = places
        .iter()
        .position(|p| p.section == mimshel_folder::Section::Devices)
        .unwrap_or(places.len());
    let pins = pinned
        .iter()
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .map(|path| Place {
            section: mimshel_folder::Section::Pinned,
            name: path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned(),
            icon: "starred-symbolic",
            path,
            remote: None,
            removable: false,
        });
    places.splice(at..at, pins);
    places
}

fn toggle(text: &str, path: &Path) -> io::Result<String> {
    use mimshel_core::config::set_value;
    let path = path
        .to_str()
        .filter(|_| path.is_absolute())
        .ok_or(io::ErrorKind::InvalidInput)?;
    let mut list = Config::from_toml(text).pinned_folders;
    if list.iter().any(|p| p == path) {
        list.retain(|p| p != path)
    } else {
        list.push(path.to_owned())
    }
    let array = list.iter().map(String::as_str).collect();
    set_value(text, "folders", "pinned", toml_edit::Value::Array(array))
        .ok_or_else(|| io::ErrorKind::InvalidData.into())
}

pub(super) fn pin(path: PathBuf, tx: Sender<Msg>) {
    std::thread::spawn(move || {
        let ok = crate::ui::config_path().is_some_and(|p| {
            crate::ui::config_store(p)
                .edit(|text| toggle(text, &path))
                .is_ok()
        });
        if ok {
            let _ = tx.send(Msg::Reload);
        } else {
            desktop_files::error(t(language_from_config(), "folder.pin_failed"));
        }
    });
}

/// Undo is intentionally limited to the last successful rename. A deleted
/// file, a reused path or a conflicting destination must never be replaced.
pub struct Undo {
    current: PathBuf,
    original: String,
    identity: (u64, u64, i64, i64),
}
fn identity(path: &Path) -> Option<(u64, u64, i64, i64)> {
    let m = path.symlink_metadata().ok()?;
    Some((m.dev(), m.ino(), m.ctime(), m.ctime_nsec()))
}
impl Undo {
    pub(super) fn record(before: &Path, after: &Path) -> Option<Self> {
        if before == after || before.parent() != after.parent() {
            return None;
        }
        Some(Self {
            current: after.to_owned(),
            original: before.file_name()?.to_str()?.to_owned(),
            identity: identity(after)?,
        })
    }
    pub(super) fn run(self) -> std::result::Result<(), String> {
        if identity(&self.current) != Some(self.identity) {
            return Err(t(language_from_config(), "folder.undo_changed").into());
        }
        desktop_files::rename(&self.current, &self.original).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn pins_preserve_other_settings() {
        let src = "[look]\nlanguage=\"ru\"\n";
        let p = Path::new("/tmp/Папка с пробелами");
        let text = toggle(src, p).unwrap();
        assert_eq!(mimshel_core::config::toml_error(&text), None);
        assert!(text.contains(src));
        assert_eq!(Config::from_toml(&text).pinned_folders.len(), 1);
        assert!(
            Config::from_toml(&toggle(&text, p).unwrap())
                .pinned_folders
                .is_empty()
        );
    }
    #[test]
    fn preview_is_bounded_and_skips_links() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("a.md");
        fs::write(&path, "я".repeat(9000)).unwrap();
        assert!(matches!(preview(&path),Some(Preview::Text(s)) if s.chars().count()==4096));
        let link = tmp.path().join("b.txt");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(preview(&link).is_none());
        fs::write(&path, b"binary\0").unwrap();
        assert!(preview(&path).is_none());
    }
    #[test]
    fn undo_refuses_a_replacement_or_collision() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        fs::write(&b, "original").unwrap();
        let undo = Undo::record(&a, &b).unwrap();
        fs::write(&a, "other").unwrap();
        assert!(undo.run().is_err());
        assert_eq!(fs::read_to_string(&a).unwrap(), "other");
        fs::remove_file(&a).unwrap();
        let undo = Undo::record(&a, &b).unwrap();
        fs::rename(&b, tmp.path().join("c")).unwrap();
        fs::write(&b, "different").unwrap();
        assert!(undo.run().is_err());
        assert!(!a.exists());
        Undo::record(&a, &b).unwrap().run().unwrap();
        assert_eq!(fs::read_to_string(a).unwrap(), "different");
    }
}
