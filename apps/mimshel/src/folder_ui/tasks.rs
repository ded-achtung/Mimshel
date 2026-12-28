//! File reads run outside the X11 event loop. Never run a file to preview it.
use super::*;
use mimshel_core::i18n::{language_from_config, t};
use mimshel_folder::view::RenameStep;
use std::io::{self, Read};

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
    identity: FileId,
}

impl Undo {
    pub(super) fn record(before: &Path, after: &Path) -> Option<Self> {
        if before == after || before.parent() != after.parent() {
            return None;
        }
        Some(Self {
            current: after.to_owned(),
            original: before.file_name()?.to_str()?.to_owned(),
            identity: FileId::read(after)?,
        })
    }
    pub(super) fn matches(&self, id: FileId) -> bool {
        self.identity.same_object(id)
    }
    pub(super) fn dir(&self) -> Option<&Path> {
        self.current.parent()
    }
}

pub(super) fn undo_group(undo: Vec<Undo>) -> std::result::Result<(), String> {
    let steps = undo
        .into_iter()
        .rev()
        .map(|u| RenameStep {
            source: u.current,
            identity: u.identity,
            name: u.original,
        })
        .collect();
    execute(steps).1.map_or(Ok(()), Err)
}

// Validate the whole group first. On a late failure keep just the completed
// steps for explicit undo. Never roll back over a newly created original.
pub(super) fn execute(steps: Vec<RenameStep>) -> (Vec<Undo>, Option<String>) {
    let language = language_from_config();
    let mut guards = Vec::with_capacity(steps.len());
    let mut names = HashSet::new();
    for step in &steps {
        let Some(guard) = desktop_files::PendingRename::start(step.source.clone()) else {
            return (Vec::new(), Some(desktop_files::changed_message().into()));
        };
        guards.push(guard);
        if FileId::read(&step.source) != Some(step.identity) {
            return (Vec::new(), Some(desktop_files::changed_message().into()));
        }
        let target = step.source.with_file_name(&step.name);
        if !names.insert(target.clone())
            || !matches!(target.symlink_metadata(),Err(e) if e.kind()==io::ErrorKind::NotFound)
        {
            return (
                Vec::new(),
                Some(t(language, "desktop.rename_exists").replace("{new}", &step.name)),
            );
        }
    }
    apply_checked(steps)
}

fn apply_checked(steps: Vec<RenameStep>) -> (Vec<Undo>, Option<String>) {
    let total = steps.len();
    let mut completed = Vec::new();
    let mut failure = None;
    // Renaming one hard link changes ctime for its siblings, too.
    let mut current = HashMap::new();
    for step in steps {
        let id = current
            .get(&step.identity)
            .copied()
            .unwrap_or(step.identity);
        match desktop_files::rename_checked(&step.source, &step.name, Some(id)) {
            Ok(after) => {
                let Some(undo) = Undo::record(&step.source, &after).filter(|u| u.matches(id))
                else {
                    failure = Some(desktop_files::changed_message().to_owned());
                    break;
                };
                current.insert(step.identity, undo.identity);
                completed.push((step.identity, undo));
            }
            Err(error) => {
                failure = Some(error);
                break;
            }
        }
    }
    if total > 1
        && let Some(message) = &mut failure
    {
        let progress = t(language_from_config(), "folder.batch_partial")
            .replace("{done}", &completed.len().to_string())
            .replace("{total}", &total.to_string());
        *message = format!("{progress} {message}");
    }
    let undo = completed
        .into_iter()
        .map(|(before, mut undo)| {
            undo.identity = current[&before];
            undo
        })
        .collect();
    (undo, failure)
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
    fn step(dir: &Path, old: &str, name: &str) -> RenameStep {
        let source = dir.join(old);
        RenameStep {
            identity: FileId::read(&source).unwrap(),
            source,
            name: name.to_string(),
        }
    }

    #[test]
    fn refuses_replaced_source_and_symlink_before_and_after_preflight() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        for symlink in [false, true] {
            let from = dir.join("from");
            let saved = dir.join("saved");
            fs::write(&from, "original").unwrap();
            let id = FileId::read(&from).unwrap();
            let plan = vec![step(dir, "from", "after")];
            fs::rename(&from, &saved).unwrap();
            if symlink {
                std::os::unix::fs::symlink(&saved, &from).unwrap();
            } else {
                fs::write(&from, "replacement").unwrap();
            }
            assert!(execute(plan).1.is_some());
            assert!(desktop_files::rename_checked(&from, "after", Some(id)).is_err());
            assert!(!dir.join("after").exists());
            assert_eq!(fs::read_to_string(&saved).unwrap(), "original");
            assert!(from.symlink_metadata().is_ok());
            fs::remove_file(from).unwrap();
        }
    }

    #[test]
    fn hard_links_share_the_new_identity_on_rename_and_undo() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        fs::write(dir.join("a"), "same").unwrap();
        fs::hard_link(dir.join("a"), dir.join("b")).unwrap();
        let (undo, failure) = execute(vec![step(dir, "a", "1"), step(dir, "b", "2")]);
        assert_eq!(failure, None);
        assert_eq!(undo.len(), 2);
        undo_group(undo).unwrap();
        assert_eq!(
            FileId::read(&dir.join("a")).unwrap(),
            FileId::read(&dir.join("b")).unwrap()
        );
        assert_eq!(fs::read_to_string(dir.join("b")).unwrap(), "same");
    }

    #[test]
    fn collision_before_and_during_batch_never_replaces_any_destination() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        for name in ["a", "b", "c"] {
            fs::write(dir.join(name), name).unwrap();
        }
        let plan = || {
            vec![
                step(dir, "a", "1"),
                step(dir, "b", "2"),
                step(dir, "c", "3"),
            ]
        };
        std::os::unix::fs::symlink("missing", dir.join("2")).unwrap();
        let (undo, error) = execute(plan());
        assert!(undo.is_empty() && error.is_some());
        assert!(dir.join("a").exists());
        // Simulate the same collision after the preflight barrier.
        let (undo, error) = apply_checked(plan());
        assert_eq!(undo.len(), 1);
        assert!(error.is_some());
        assert_eq!(fs::read_to_string(dir.join("1")).unwrap(), "a");
        assert_eq!(fs::read_link(dir.join("2")).unwrap(), Path::new("missing"));
        assert!(dir.join("b").exists() && dir.join("c").exists());
        assert!(!dir.join("3").exists());
        undo_group(undo).unwrap();
        assert!(dir.join("a").exists());
    }

    #[test]
    fn undo_refuses_a_replacement_or_collision() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a");
        let b = tmp.path().join("b");
        fs::write(&b, "original").unwrap();
        let undo = Undo::record(&a, &b).unwrap();
        fs::write(&a, "other").unwrap();
        assert!(undo_group(vec![undo]).is_err());
        assert_eq!(fs::read_to_string(&a).unwrap(), "other");
        fs::remove_file(&a).unwrap();
        let undo = Undo::record(&a, &b).unwrap();
        fs::rename(&b, tmp.path().join("c")).unwrap();
        fs::write(&b, "different").unwrap();
        assert!(undo_group(vec![undo]).is_err());
        assert!(!a.exists());
        undo_group(vec![Undo::record(&a, &b).unwrap()]).unwrap();
        assert_eq!(fs::read_to_string(a).unwrap(), "different");
    }
}
