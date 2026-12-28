//! Что лежит на рабочем столе: файлы и папки из папки «Рабочий стол»
//! (`xdg-user-dir DESKTOP`) с названием и именем значка.
//!
//! Тип файла — по стандарту freedesktop (shared-mime-info): расширение →
//! тип по `globs2`, тип → значок (`image/png` → `image-png`, общий — из
//! `generic-icons`, например `image-x-generic`). Ярлык `.desktop` — значком
//! и названием своей программы.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use mimshel_apps::Locale;
use mimshel_apps::entry::DesktopEntry;

/// Что за значок.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Folder,
    File,
    /// Ярлык программы (`.desktop`).
    Launcher,
}

/// Snapshot of the directory entry itself, including a symlink rather than its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct FileId {
    dev: u64,
    ino: u64,
    changed: (i64, i64),
    pub modified: (i64, i64),
}

impl From<&std::fs::Metadata> for FileId {
    fn from(m: &std::fs::Metadata) -> Self {
        use std::os::unix::fs::MetadataExt;
        Self {
            dev: m.dev(),
            ino: m.ino(),
            changed: (m.ctime(), m.ctime_nsec()),
            modified: (m.mtime(), m.mtime_nsec()),
        }
    }
}

impl FileId {
    pub fn read(path: &Path) -> Option<Self> {
        path.symlink_metadata().ok().as_ref().map(Self::from)
    }

    pub fn same_object(self, other: Self) -> bool {
        (self.dev, self.ino) == (other.dev, other.ino)
    }
}

/// Значок на столе.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub id: Option<FileId>,
    pub path: PathBuf,
    /// Подпись: имя файла или название программы у ярлыка.
    pub name: String,
    pub kind: Kind,
    /// Имена значка в теме по порядку (первый найденный и берётся).
    pub icons: Vec<String>,
    /// Размер файла в байтах (у папки — 0).
    pub size: u64,
}

/// Типы файлов системы: расширение → тип и тип → общий значок.
#[derive(Default)]
pub struct MimeDb {
    /// `*.png` → `image/png` (с наибольшим весом; длинные расширения —
    /// `tar.gz` — тоже).
    by_ext: HashMap<String, String>,
    generic: HashMap<String, String>,
}

impl MimeDb {
    /// Из `/usr/share/mime` и `~/.local/share/mime`.
    pub fn load() -> MimeDb {
        let mut dirs = vec![PathBuf::from("/usr/share/mime")];
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join(".local/share/mime"));
        }
        let mut db = MimeDb::default();
        for dir in dirs {
            if let Ok(text) = std::fs::read_to_string(dir.join("globs2")) {
                db.add_globs(&text);
            }
            if let Ok(text) = std::fs::read_to_string(dir.join("generic-icons")) {
                db.add_generic(&text);
            }
        }
        db
    }

    /// Строки `вес:тип:*.расш` — берём простые `*.расш` с наибольшим весом.
    fn add_globs(&mut self, text: &str) {
        let mut weights: HashMap<String, u32> = HashMap::new();
        for line in text.lines().filter(|l| !l.starts_with('#')) {
            let mut parts = line.splitn(4, ':');
            let (Some(w), Some(mime), Some(glob)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            let Some(ext) = glob.strip_prefix("*.") else {
                continue;
            };
            if ext.contains(['*', '?', '[']) {
                continue;
            }
            let w: u32 = w.parse().unwrap_or(50);
            let ext = ext.to_lowercase();
            if weights.get(&ext).is_none_or(|&old| w > old) {
                weights.insert(ext.clone(), w);
                self.by_ext.insert(ext, mime.to_string());
            }
        }
    }

    fn add_generic(&mut self, text: &str) {
        for line in text.lines() {
            if let Some((mime, icon)) = line.split_once(':') {
                self.generic.insert(mime.to_string(), icon.to_string());
            }
        }
    }

    /// Тип файла по имени (`отчёт.tar.gz` → `application/x-compressed-tar`).
    pub fn mime(&self, name: &str) -> Option<&str> {
        let lower = name.to_lowercase();
        // Сначала самое длинное расширение: «tar.gz» раньше «gz».
        let mut rest = lower.as_str();
        while let Some((_, ext)) = rest.split_once('.') {
            if let Some(m) = self.by_ext.get(ext) {
                return Some(m);
            }
            rest = ext;
        }
        None
    }

    /// Имена значков для типа: свой, общий, общий по первой части, запасной.
    pub fn icons(&self, mime: Option<&str>) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(m) = mime {
            out.push(m.replace('/', "-"));
            if let Some(g) = self.generic.get(m) {
                out.push(g.clone());
            }
            if let Some((major, _)) = m.split_once('/') {
                out.push(format!("{major}-x-generic"));
            }
        }
        out.push("text-x-generic".into());
        out.push("unknown".into());
        out
    }
}

/// Значки для папки `dir`: скрытые (с точки) не показываются; папки — первыми,
/// дальше по имени без учёта регистра.
pub fn scan(dir: &Path, mime: &MimeDb, locale: Option<&Locale>) -> Vec<Item> {
    scan_with(dir, mime, locale, false)
}

/// A failed read and an empty directory are different UI states.
pub struct Listing {
    pub items: Vec<Item>,
    pub error: Option<std::io::ErrorKind>,
}

pub fn scan_with(dir: &Path, mime: &MimeDb, locale: Option<&Locale>, hidden: bool) -> Vec<Item> {
    listing(dir, mime, locale, hidden).items
}

fn sort_items(items: &mut [Item]) {
    // Unicode case conversion is substantially more expensive than comparing keys.
    items.sort_by_cached_key(|i| (i.kind != Kind::Folder, i.name.to_lowercase()));
}

pub fn listing(dir: &Path, mime: &MimeDb, locale: Option<&Locale>, hidden: bool) -> Listing {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            return Listing {
                items: Vec::new(),
                error: Some(e.kind()),
            };
        }
    };
    let mut error = None;
    let mut items: Vec<Item> = entries
        .filter_map(|entry| {
            let e = entry.map_err(|e| error = Some(e.kind())).ok()?;
            let file_name = e.file_name().to_string_lossy().into_owned();
            if file_name.starts_with('.') && !hidden {
                return None;
            }
            let path = e.path();
            let entry = path.symlink_metadata().ok();
            let id = entry.as_ref().map(FileId::from);
            // Ordinary entries need only one stat. Follow links for display only.
            let info = match entry {
                Some(m) if m.is_symlink() => path.metadata().ok(),
                other => other,
            };
            if info.as_ref().is_some_and(|m| m.is_dir()) {
                return Some(Item {
                    id,
                    path,
                    name: file_name,
                    kind: Kind::Folder,
                    icons: vec!["folder".into()],
                    size: 0,
                });
            }
            let size = info.map_or(0, |m| m.len());
            // Чужой ярлык (из архива, из загрузок) — под своим именем файла и
            // значком ярлыка: подпись и значок из файла выдали бы его за документ.
            if file_name.ends_with(".desktop") && !trusted_launcher(&path) {
                return Some(Item {
                    id,
                    path,
                    name: file_name,
                    kind: Kind::Launcher,
                    icons: vec![
                        "application-x-desktop".into(),
                        "application-x-executable".into(),
                    ],
                    size,
                });
            }
            if file_name.ends_with(".desktop")
                && let Ok(text) = std::fs::read_to_string(&path)
            {
                let entry = DesktopEntry::parse(&text);
                let name = entry
                    .localized("Name", locale)
                    .unwrap_or_else(|| file_name.trim_end_matches(".desktop").to_string());
                let mut icons: Vec<String> = entry.string("Icon").into_iter().collect();
                icons.push("application-x-executable".into());
                return Some(Item {
                    id,
                    path,
                    name,
                    kind: Kind::Launcher,
                    icons,
                    size,
                });
            }
            let icons = mime.icons(mime.mime(&file_name));
            Some(Item {
                id,
                path,
                name: file_name,
                kind: Kind::File,
                icons,
                size,
            })
        })
        .collect();
    sort_items(&mut items);
    Listing { items, error }
}

/// A launcher is trusted when its file has the execute bit: a downloaded
/// file does not get it, and the user gives it by agreeing to run the
/// launcher once (the program sets the bit then).
///
/// That only holds where the bit means something. On a USB stick with
/// exFAT, FAT or NTFS, on a phone, a CD or a network share every file is
/// «executable», so a file from there named `Photos.desktop` showed up as a
/// folder called «Holiday photos» and ran its command on a double click.
/// Launchers on such file systems are never trusted: they keep their file
/// name and the question is asked every time.
pub fn trusted_launcher(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        && !free_modes(path)
}

/// Whether `path` is on a file system that hands the execute bit to every
/// file (or takes it from the other side, as a phone or a share does).
fn free_modes(path: &Path) -> bool {
    let Ok(real) = std::fs::canonicalize(path) else {
        return false;
    };
    let mounts = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    fs_type(&mounts, &real).is_some_and(no_modes)
}

fn no_modes(fs: &str) -> bool {
    const FREE: [&str; 11] = [
        "vfat", "msdos", "exfat", "ntfs", "ntfs3", "iso9660", "udf", "cifs", "smb3", "nfs", "9p",
    ];
    FREE.contains(&fs) || fs.starts_with("fuse") || fs.starts_with("nfs")
}

/// The type of the file system `path` is on, from the text of
/// `/proc/self/mountinfo`: the mount with the longest mount point above the
/// path (the last such line wins — a later mount covers an earlier one).
fn fs_type<'a>(mountinfo: &'a str, path: &Path) -> Option<&'a str> {
    let mut best: Option<(usize, &str)> = None;
    for line in mountinfo.lines() {
        let Some((before, after)) = line.split_once(" - ") else {
            continue;
        };
        let (Some(point), Some(fs)) = (before.split(' ').nth(4), after.split(' ').next()) else {
            continue;
        };
        // Spaces and the like are written as octal: `\040`.
        let point = unescape_octal(point);
        if path.starts_with(&point) && best.is_none_or(|(len, _)| point.len() >= len) {
            best = Some((point.len(), fs));
        }
    }
    best.map(|(_, fs)| fs)
}

fn unescape_octal(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let code = (bytes[i] == b'\\')
            .then(|| s.get(i + 1..i + 4))
            .flatten()
            .and_then(|digits| u8::from_str_radix(digits, 8).ok());
        match code {
            Some(byte) => {
                out.push(byte);
                i += 4;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A free name in `dir`: `name`, `name 2`, `name 3`… (for a file the number
/// goes before the extension: `photo 2.jpg`). `reserved` holds names already
/// given out in the same batch. Broken symlinks count as taken
/// (`Path::exists` would miss them).
///
/// When the folder cannot be asked at all (not a directory, no permission,
/// a dead mount, a name too long) no name can be called free or taken: the
/// candidate is returned as it is and the file operation itself reports the
/// real error. Looking further would never end — on the main thread that
/// froze the whole shell.
pub fn free_name_reserved(
    dir: &Path,
    name: impl AsRef<std::ffi::OsStr>,
    reserved: &HashSet<PathBuf>,
) -> PathBuf {
    /// More copies of one name than anyone makes; only a bound for the loop.
    const TRIES: u32 = 10_000;
    enum Name {
        Free,
        Taken,
        Unknown,
    }
    let look = |p: &Path| {
        if reserved.contains(p) {
            return Name::Taken;
        }
        match std::fs::symlink_metadata(p) {
            Ok(_) => Name::Taken,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Name::Free,
            Err(_) => Name::Unknown,
        }
    };
    let name = Path::new(name.as_ref());
    let first = dir.join(name);
    if !matches!(look(&first), Name::Taken) {
        return first;
    }
    let stem = name.file_stem().unwrap_or(name.as_os_str());
    for n in 2..TRIES {
        let mut candidate = stem.to_owned();
        candidate.push(format!(" {n}"));
        if let Some(ext) = name.extension() {
            candidate.push(".");
            candidate.push(ext);
        }
        let next = dir.join(candidate);
        if !matches!(look(&next), Name::Taken) {
            return next;
        }
    }
    first
}

pub fn free_name(dir: &Path, name: impl AsRef<std::ffi::OsStr>) -> PathBuf {
    free_name_reserved(dir, name, &HashSet::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_first_and_equal_unicode_keys_keep_their_order() {
        let mut items: Vec<_> = ["Я", "Б", "б", "Ю", "а"]
            .into_iter()
            .map(|name| Item {
                id: None,
                name: name.into(),
                path: name.into(),
                kind: if name == "Ю" {
                    Kind::Folder
                } else {
                    Kind::File
                },
                icons: vec![],
                size: 0,
            })
            .collect();
        sort_items(&mut items);
        assert_eq!(
            items.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(),
            ["Ю", "а", "Б", "б", "Я"]
        );
    }

    #[test]
    fn listing_distinguishes_unavailable_from_empty() {
        let path = std::env::temp_dir().join(format!("mimshel-empty-{}", std::process::id()));
        let mime = MimeDb::load();
        std::fs::create_dir(&path).unwrap();
        let data = listing(&path, &mime, None, false);
        assert!(data.items.is_empty() && data.error.is_none());
        std::fs::remove_dir(&path).unwrap();
        assert_eq!(
            listing(&path, &mime, None, false).error,
            Some(std::io::ErrorKind::NotFound)
        );
    }

    #[test]
    fn launchers_on_a_stick_are_not_trusted() {
        let mounts = "\
22 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw\n\
40 22 0:35 / /run/user/1000 rw,nosuid - tmpfs tmpfs rw\n\
90 22 8:17 / /run/media/u/USB\\040DISK rw,nosuid,nodev - exfat /dev/sdb1 rw,uid=1000\n\
95 40 0:60 / /run/user/1000/gvfs rw,nosuid,nodev - fuse.gvfsd-fuse gvfsd-fuse rw\n";
        let fs = |p: &str| fs_type(mounts, Path::new(p));
        assert_eq!(fs("/home/u/Desktop/a.desktop"), Some("ext4"));
        assert_eq!(fs("/run/media/u/USB DISK/Photos.desktop"), Some("exfat"));
        assert_eq!(
            fs("/run/user/1000/gvfs/mtp/x.desktop"),
            Some("fuse.gvfsd-fuse")
        );
        assert_eq!(fs("/run/user/1000/x"), Some("tmpfs"));
        assert!(no_modes("exfat") && no_modes("ntfs3") && no_modes("fuse.gvfsd-fuse"));
        assert!(no_modes("nfs4") && !no_modes("ext4") && !no_modes("btrfs") && !no_modes("tmpfs"));
        assert_eq!(unescape_octal("a\\040b\\134"), "a b\\");
    }

    fn db() -> MimeDb {
        let mut db = MimeDb::default();
        db.add_globs(
            "# comment\n50:image/png:*.png\n40:image/apng:*.png\n50:application/x-compressed-tar:*.tar.gz\n\
             50:application/gzip:*.gz\n50:text/plain:*.txt\n50:application/pdf:*.pdf\n",
        );
        db.add_generic("application/pdf:x-office-document\n");
        db
    }

    #[test]
    fn mime_and_icons() {
        let db = db();
        assert_eq!(
            db.mime("Фото.PNG"),
            Some("image/png"),
            "больший вес, регистр не важен"
        );
        assert_eq!(
            db.mime("архив.tar.gz"),
            Some("application/x-compressed-tar")
        );
        assert_eq!(db.mime("просто.gz"), Some("application/gzip"));
        assert_eq!(db.mime("без-расширения"), None);
        assert_eq!(
            db.icons(Some("application/pdf"))[..3],
            [
                "application-pdf",
                "x-office-document",
                "application-x-generic"
            ]
        );
        assert_eq!(db.icons(None), ["text-x-generic", "unknown"]);
    }

    #[test]
    fn scan_sorts_folders_first_and_reads_launchers() {
        let dir = std::env::temp_dir().join(format!("shell-desktop-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Проекты")).unwrap();
        std::fs::write(dir.join("заметка.txt"), "x").unwrap();
        std::fs::write(dir.join("Анкета.pdf"), "x").unwrap();
        std::fs::write(dir.join(".скрытый"), "x").unwrap();
        std::fs::write(
            dir.join("vlc.desktop"),
            "[Desktop Entry]\nName=VLC\nName[ru]=Медиаплеер\nIcon=vlc\nExec=vlc\n",
        )
        .unwrap();
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(
                dir.join("vlc.desktop"),
                std::fs::Permissions::from_mode(0o755),
            )
            .unwrap();
        }
        // Без права на выполнение — притворяется документом: не верим.
        std::fs::write(
            dir.join("счёт.desktop"),
            "[Desktop Entry]\nName=Счёт.pdf\nIcon=application-pdf\nExec=sh -c x\n",
        )
        .unwrap();
        let ru = Locale::parse("ru_RU.UTF-8");
        let items = scan(&dir, &db(), ru.as_ref());
        let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Проекты",
                "Анкета.pdf",
                "заметка.txt",
                "Медиаплеер",
                "счёт.desktop"
            ]
        );
        assert_eq!(items[0].kind, Kind::Folder);
        assert_eq!(items[3].icons[0], "vlc");
        assert_eq!(items[4].kind, Kind::Launcher);
        assert_eq!(items[4].icons[0], "application-x-desktop");
        assert_eq!(free_name(&dir, "Проекты"), dir.join("Проекты 2"));
        assert_eq!(free_name(&dir, "заметка.txt"), dir.join("заметка 2.txt"));
        assert_eq!(free_name(&dir, "новый.txt"), dir.join("новый.txt"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
    #[test]
    fn reserved_names_and_dangling_symlinks_are_occupied() {
        use std::os::unix::fs::symlink;

        let id = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("shell-safe-names-{}-{id}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("документ.txt"), "старый").unwrap();
        let mut reserved = HashSet::new();
        use std::{ffi::OsStr, os::unix::ffi::OsStrExt};
        let raw = OsStr::from_bytes(b"legacy-\xff.\xfe");
        std::fs::write(dir.join(raw), b"one").unwrap();
        assert_eq!(
            free_name(&dir, raw),
            dir.join(OsStr::from_bytes(b"legacy-\xff 2.\xfe"))
        );
        let first = free_name_reserved(&dir, "документ.txt", &reserved);
        assert_eq!(first.file_name().unwrap(), "документ 2.txt");
        reserved.insert(first);
        let second = free_name_reserved(&dir, "документ.txt", &reserved);
        assert_eq!(second.file_name().unwrap(), "документ 3.txt");

        symlink(dir.join("нет-файла"), dir.join("битая ссылка")).unwrap();
        assert_eq!(free_name(&dir, "битая ссылка"), dir.join("битая ссылка 2"));
        // A place that cannot be asked (a file where a folder is expected,
        // a name too long for the disk): the search ends at once and the
        // operation itself will report the error.
        let not_a_folder = dir.join("заметка.txt");
        assert_eq!(free_name(&not_a_folder, "a"), not_a_folder.join("a"));
        let long = "я".repeat(127);
        std::fs::write(dir.join(&long), "").unwrap();
        assert_eq!(free_name(&dir, &long), dir.join(format!("{long} 2")));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
