use super::{Destination, Mode, Rect};
use crate::platform::{self, Result};
use mimshel_core::i18n::Language;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use tempfile::NamedTempFile;
use toml_edit::{DocumentMut, value};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preferences {
    pub mode: Mode,
    pub area: Option<Rect>,
    pub destination: Destination,
    pub delay: u8,
    pub preview: bool,
    pub auto_copy: bool,
}

impl Preferences {
    fn path() -> Option<PathBuf> {
        mimshel_core::config::path().map(|p| p.with_file_name("screenshot.toml"))
    }

    pub fn load() -> Self {
        let text = Self::path()
            .and_then(|p| fs::read_to_string(p).ok())
            .unwrap_or_default();
        Self::parse(&text)
    }

    fn parse(text: &str) -> Self {
        let doc = text.parse::<DocumentMut>().unwrap_or_default();
        let string = |key| doc.get(key).and_then(|v| v.as_str());
        let area = string("area").and_then(|s| {
            let mut numbers = s.split(',').map(|s| s.parse::<u16>().ok().map(i32::from));
            let mut next = || numbers.next().flatten();
            let rect = Rect::new(next()?, next()?, next()?, next()?);
            (rect.w > 0 && rect.h > 0).then_some(rect)
        });
        Self {
            area,
            mode: match string("mode") {
                Some("window") => Mode::Window,
                Some("screen") => Mode::Screen,
                _ => Mode::Area,
            },
            destination: match string("destination") {
                Some("desktop") => Destination::Desktop,
                Some("clipboard") => Destination::Clipboard,
                _ => Destination::Pictures,
            },
            delay: match doc.get("delay").and_then(|v| v.as_integer()) {
                Some(n @ (5 | 10)) => n as u8,
                _ => 0,
            },
            preview: doc.get("preview").and_then(|v| v.as_bool()).unwrap_or(true),
            auto_copy: doc
                .get("auto_copy")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
        }
    }

    fn text(&self) -> String {
        let mut doc = DocumentMut::new();
        doc["mode"] = value(match self.mode {
            Mode::Area => "area",
            Mode::Window => "window",
            Mode::Screen => "screen",
        });
        doc["destination"] = value(match self.destination {
            Destination::Pictures => "pictures",
            Destination::Desktop => "desktop",
            Destination::Clipboard => "clipboard",
        });
        doc["delay"] = value(i64::from(self.delay));
        doc["preview"] = value(self.preview);
        doc["auto_copy"] = value(self.auto_copy);
        if let Some(r) = self.area {
            doc["area"] = value(format!("{},{},{},{}", r.x, r.y, r.w, r.h));
        }
        doc.to_string()
    }

    pub fn save(&self) -> io::Result<()> {
        let Some(path) = Self::path() else {
            return Ok(());
        };
        let dir = path
            .parent()
            .ok_or_else(|| io::Error::other("Нет папки настроек"))?;
        fs::create_dir_all(dir)?;
        let mut file = NamedTempFile::new_in(dir)?;
        file.write_all(self.text().as_bytes())?;
        file.persist(path)?;
        Ok(())
    }
}

pub fn save_png(bytes: &[u8], dest: Destination, lang: Language) -> Result<PathBuf> {
    let dir = match dest {
        Destination::Pictures => {
            let pics = Command::new("xdg-user-dir")
                .arg("PICTURES")
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| String::from_utf8(o.stdout).ok())
                .map(|s| PathBuf::from(s.trim()))
                .filter(|p| p.is_absolute())
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Pictures")))
                .ok_or("Нет папки изображений")?;
            pics.join(lang.text("shot.folder"))
        }
        Destination::Desktop => crate::desktop_files::desktop_dir(),
        Destination::Clipboard => return Err("Не выбрана папка".into()),
    };
    let time = Command::new("date").arg("+%Y-%m-%d %H.%M.%S").output()?;
    let time = String::from_utf8(time.stdout)?;
    let name = format!("{} {}", lang.text("shot.title"), time.trim());
    Ok(publish(&dir, &name, bytes)?)
}

/// A browser or a folder watcher should only ever see complete PNGs.
fn publish(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let mut tmp = NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)?;
    for n in 1..=999 {
        let suffix = if n == 1 {
            String::new()
        } else {
            format!(" ({n})")
        };
        let path = dir.join(format!("{name}{suffix}.png"));
        match tmp.persist_noclobber(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => tmp = e.file,
            Err(e) => return Err(e.error),
        }
    }
    Err(io::Error::other("Не удалось выбрать имя файла"))
}

pub fn copy(bytes: &[u8], saved: Option<&Path>) -> Result<()> {
    // The helper needs only the display name. The PNG is the snapshot.
    let path = saved
        .and_then(Path::file_name)
        .map_or(&[][..], OsStrExt::as_bytes);
    let len = u16::try_from(path.len())?;
    let mut child = Command::new(std::env::current_exe()?)
        .args(["screenshot", "--clipboard-owner"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    {
        let mut input = child.stdin.take().ok_or("Нет канала PNG")?;
        input.write_all(&len.to_le_bytes())?;
        input.write_all(path)?;
        input.write_all(bytes)?;
    }
    let ready = child
        .stdout
        .take()
        .ok_or("Нет канала ответа")?
        .read_exact(&mut [0]);
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(ready?)
}

/// The saved screenshot may be edited or replaced at any time. Serve file
/// and URL requests from the same immutable bytes as image/png.
struct ClipboardFile {
    name: std::ffi::OsString,
    temporary: Option<tempfile::TempDir>,
}

impl ClipboardFile {
    fn new(saved: &Path) -> Self {
        Self {
            name: saved
                .file_name()
                .unwrap_or_else(|| "Screenshot.png".as_ref())
                .to_owned(),
            temporary: None,
        }
    }

    fn path(&mut self, png: &[u8]) -> io::Result<PathBuf> {
        let runtime = crate::ipc::socket_path()?;
        let dir = runtime
            .parent()
            .ok_or_else(|| io::Error::other("Нет каталога сеанса"))?;
        self.path_in(dir, png)
    }

    fn path_in(&mut self, dir: &Path, png: &[u8]) -> io::Result<PathBuf> {
        if self.temporary.is_none() {
            self.temporary = Some(
                tempfile::Builder::new()
                    .prefix("Screenshot-")
                    .tempdir_in(dir)?,
            );
        }
        let parent = self.temporary.as_ref().unwrap().path();
        let path = parent.join(&self.name);
        // A recipient may have moved or edited the temporary copy too.
        // Publish a fresh snapshot atomically at the same URL.
        let mut file = NamedTempFile::new_in(parent)?;
        file.write_all(png)?;
        file.persist(&path)?;
        Ok(path)
    }
}

pub fn serve() -> Result<()> {
    let mut input = io::stdin().lock();
    let mut size = [0; 2];
    input.read_exact(&mut size)?;
    let mut path = vec![0; u16::from_le_bytes(size) as usize];
    input.read_exact(&mut path)?;
    let mut file = ClipboardFile::new(Path::new(&std::ffi::OsString::from_vec(path)));
    let mut png = Vec::new();
    input.read_to_end(&mut png)?;
    drop(input);
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("Ожидался PNG".into());
    }
    platform::serve_png(
        png,
        |bytes| file.path(bytes).ok(),
        || {
            let mut out = io::stdout().lock();
            out.write_all(&[1])?;
            out.flush()?;
            Ok(())
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn clipboard_file_survives_same_size_replacement_and_removal() {
        let dir = tempfile::tempdir().unwrap();
        let saved = publish(dir.path(), "Shot", b"one").unwrap();
        let mut clip = ClipboardFile::new(&saved);
        fs::write(&saved, b"two").unwrap();
        let path = clip.path_in(dir.path(), b"one").unwrap();
        assert_ne!(path, saved);
        assert_eq!(path.file_name(), saved.file_name());
        assert_eq!(fs::read(&path).unwrap(), b"one");
        assert_eq!(fs::read(&saved).unwrap(), b"two");
        fs::remove_file(&saved).unwrap();
        fs::write(&path, b"new").unwrap();
        assert_eq!(clip.path_in(dir.path(), b"one").unwrap(), path);
        assert_eq!(fs::read(&path).unwrap(), b"one");
        drop(clip);
        assert!(!path.exists());
    }
    #[test]
    fn two_shots_in_one_second_are_private_and_distinct() {
        let dir = tempfile::tempdir().unwrap();
        let a = publish(dir.path(), "Снимок", b"old").unwrap();
        let b = publish(dir.path(), "Снимок", b"new").unwrap();
        assert_ne!(a, b);
        assert_eq!(
            fs::metadata(&a).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(fs::read(a).unwrap(), b"old");
        assert_eq!(fs::read(b).unwrap(), b"new");
    }

    #[test]
    fn preferences_roundtrip_and_validate() {
        assert!(Preferences::parse("destination='pictures'").auto_copy);
        let manual = Preferences::parse("auto_copy=false");
        assert!(!manual.auto_copy);
        assert_eq!(Preferences::parse(&manual.text()), manual);
        let p = Preferences::parse(
            "mode='window'\ndestination='clipboard'\narea='1,2,304,205'\ndelay=10\npreview=false",
        );
        assert_eq!(p, Preferences::parse(&p.text()));
        assert_eq!(p.area, Some(Rect::new(1, 2, 304, 205)));
        assert_eq!(p.delay, 10);
        assert!(!p.preview);
        assert_eq!(
            Preferences::parse("area='999999999,0,1,1'\ndelay=-1"),
            Preferences::parse("")
        );
    }
}
