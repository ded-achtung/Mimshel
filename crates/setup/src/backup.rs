//! Резервные копии настроек и откат (`mimshel backup`, `mimshel backups`,
//! `mimshel restore`). Копии — в `~/.local/share/mimshel/backups`; прежняя папка
//! macos-look переезжает туда целиком, с самой первой копией «как было до
//! всего».
//!
//! В копии: настройки Xfce (xfconf), настройки и значки Plank, свой файл
//! настроек Mimshel, автозапуски Plank и xfce4-notifyd, отметка о теме GTK4. Откат
//! возвращает их, убирает только свои ссылки GTK4, ярлыки и автозапуски со своей пометкой и
//! перезапускает части Xfce. A copy made with Mimshel's parts on is finished
//! by applying its own settings again (`parts::apply`).

pub(crate) mod notify;

use crate::cli_println as println;
use std::path::{Path, PathBuf};

use mimshel_core::config::Config;
use sha2::{Digest, Sha256};
use std::{fs, io};

use crate::paths::{Paths, SHORTCUTS};
use crate::sys::{
    home, is_managed, kill, kill_daemon, output, read, run, running, spawn, xget, xreset,
};

/// Папка копий. Прежняя (от macos-look) при первом обращении переезжает сюда.
pub fn backup_dir() -> PathBuf {
    let dir = Paths::new().data.join("backups");
    let old = home().join(".local/share/macos-look/backups");
    if !dir.exists() && old.is_dir() {
        if mimshel_core::names::previewing() {
            return old;
        }
        let _ = std::fs::create_dir_all(Paths::new().data);
        if let Err(e) = std::fs::rename(&old, &dir) {
            eprintln!("Не перенести копии из {}: {e}", old.display());
            return old;
        }
    }
    dir
}

fn xfconf_dir() -> PathBuf {
    home().join(".config/xfce4/xfconf/xfce-perchannel-xml")
}

/// Копии по порядку (самая первая — «как было»).
pub fn list() -> Vec<PathBuf> {
    list_in(&backup_dir())
}

fn list_in(root: &Path) -> Vec<PathBuf> {
    candidates(root)
        .unwrap_or_default()
        .into_iter()
        .filter(|p| validate(p).is_ok())
        .collect()
}

// Keep incomplete copies in chronological order. Filtering before choosing
// the first one silently changes the rollback target.
fn candidates(root: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(root) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        other => other?,
    };
    let mut all = Vec::new();
    for entry in entries {
        let entry = entry?;
        if !entry.file_name().as_encoded_bytes().starts_with(b".") && entry.file_type()?.is_dir() {
            all.push(entry.path());
        }
    }
    all.sort();
    Ok(all)
}

pub fn inventory() -> io::Result<Vec<(PathBuf, io::Result<()>)>> {
    Ok(candidates(&backup_dir())?
        .into_iter()
        .map(|p| {
            let result = validate(&p);
            (p, result)
        })
        .collect())
}

/// Capture the old settings before the first CLI or graphical change.
pub fn ensure_original() -> io::Result<()> {
    if !candidates(&backup_dir())?
        .iter()
        .any(|p| validate(p).is_ok())
    {
        println!("▶ Первая копия настроек «original» — к ней вернёт mimshel restore");
        make("original")
            .and_then(|path| validate(&path))
            .map_err(|e| {
                io::Error::other(format!(
                    "не сделать копию настроек перед первым применением: {e}"
                ))
            })?;
    }
    Ok(())
}

/// Сохранить копию; `label` — пометка в имени папки.
pub fn make(label: &str) -> std::io::Result<PathBuf> {
    let stamp = output(&["date", "+%Y%m%d-%H%M%S-%N"])
        .ok_or_else(|| io::Error::other("не удалось получить дату"))?;
    publish(&backup_dir(), stamp.trim(), label, save)
}

// Only a completed snapshot is visible. Non-empty destinations are never
// replaced by rename(2), even if two processes select the same name.
fn publish(
    root: &Path,
    stamp: &str,
    label: &str,
    save: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<PathBuf> {
    if label.contains(['/', '\n', '\r', '\0']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "некорректная метка копии",
        ));
    }
    fs::create_dir_all(root)?;
    let temp = tempfile::Builder::new()
        .prefix(".pending-")
        .tempdir_in(root)?;
    let src = temp.path();
    save(src)?;
    fs::write(src.join("version"), "3")?;
    fs::write(src.join("sha256"), digest(src)?)?;
    // A manual or before-restore snapshot can be the last copy of a
    // broken config. Preserve its bytes, but never offer it as restorable.
    validate_layout(src)?;
    for index in 1..=10000 {
        let suffix = if index == 1 {
            String::new()
        } else {
            format!("-{index}")
        };
        let dest = root.join(format!("{stamp}-{label}{suffix}"));
        if dest.try_exists()? {
            continue;
        }
        match fs::rename(src, &dest) {
            Ok(()) => {
                let _ = temp.keep();
                return Ok(dest);
            }
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::AlreadyExists | io::ErrorKind::DirectoryNotEmpty
                ) =>
            {
                continue;
            }
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "нет свободного имени для копии",
    ))
}

// Include file names, kinds, contents and symlink targets. Never follow links
// within saved settings, which may legitimately point outside the backup.
fn digest(root: &Path) -> io::Result<String> {
    use std::os::unix::ffi::OsStrExt;
    fn add(hash: &mut Sha256, bytes: &[u8]) {
        hash.update((bytes.len() as u64).to_le_bytes());
        hash.update(bytes);
    }
    fn visit(dir: &Path, hash: &mut Sha256, top: bool) -> io::Result<()> {
        let mut files = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
        files.sort_by_key(|e| e.file_name());
        for e in files {
            if top && e.file_name() == "sha256" {
                continue;
            }
            add(hash, e.file_name().as_bytes());
            let kind = e.file_type()?;
            if kind.is_symlink() {
                hash.update(b"L");
                add(hash, fs::read_link(e.path())?.as_os_str().as_bytes());
            } else if kind.is_dir() {
                hash.update(b"D");
                visit(&e.path(), hash, false)?;
                add(hash, b"");
            } else if kind.is_file() {
                hash.update(b"F");
                let mut file = fs::File::open(e.path())?;
                hash.update(file.metadata()?.len().to_le_bytes());
                io::copy(&mut file, hash)?;
            } else {
                return Err(invalid());
            }
        }
        Ok(())
    }
    let mut hash = Sha256::new();
    visit(root, &mut hash, true)?;
    Ok(format!("{:x}", hash.finalize()))
}

fn invalid() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "неполная или повреждённая резервная копия",
    )
}

fn saved_config(src: &Path) -> io::Result<Option<String>> {
    match fs::read_to_string(src.join("shell-config.toml")) {
        Ok(text) => {
            let text = mimshel_core::config::migrate_names(&text).unwrap_or(text);
            crate::config_store::validate(&text)?;
            Ok(Some(text))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn validate(src: &Path) -> io::Result<()> {
    validate_layout(src)?;
    saved_config(src).map(drop)
}

fn validate_layout(src: &Path) -> io::Result<()> {
    if !src.symlink_metadata()?.is_dir() || !src.join("plank.dconf").is_file() {
        return Err(invalid());
    }
    fs::read_to_string(src.join("plank.dconf"))?;
    let mark = |name: &str| -> io::Result<bool> {
        match fs::read_to_string(src.join("had").join(name))?.trim() {
            "yes" => Ok(true),
            "no" => Ok(false),
            _ => Err(invalid()),
        }
    };
    // These are written last, also in the two older formats.
    mark("plank.desktop")?;
    mark("gtk-4.0")?;
    let version = src.join("version");
    let checksum = src.join("sha256");
    let format = if version.try_exists()? || checksum.try_exists()? {
        let version = fs::read_to_string(version)?;
        if !matches!(version.as_str(), "1" | "2" | "3")
            || fs::read_to_string(checksum)? != digest(src)?
        {
            return Err(invalid());
        }
        version
    } else {
        String::new()
    };
    if format == "3" {
        notify::validate(src)?;
        for file in ["config-target", "config-link"] {
            if !src.join(file).symlink_metadata()?.is_file() {
                return Err(invalid());
            }
        }
        for name in entries()
            .map(|e| e.name)
            .chain(["autostart", "shell-config"])
        {
            let meta = src.join("parents").join(name).symlink_metadata()?;
            if !meta.is_file() || meta.len() == 0 {
                return Err(invalid());
            }
        }
    }
    if matches!(format.as_str(), "2" | "3") {
        for entry in entries() {
            entry.validate(src)?;
        }
        if !src.join("shell-config.toml").symlink_metadata()?.is_file() {
            return Err(invalid());
        }
    } else if format == "1"
        || src.join("files").try_exists()?
        || src.join("had/mimeapps.list").try_exists()?
    {
        for Entry { name, .. } in kept_files() {
            // Backups predating configurable shortcuts have no marker.
            if matches!(name, "shortcut-keys" | "window-keys")
                && !src.join("had").join(name).try_exists()?
            {
                continue;
            }
            if mark(name)? && !src.join("files").join(name).symlink_metadata()?.is_file() {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

fn save(dest: &Path) -> io::Result<()> {
    for folder in ["had", "files", "links", "resolved", "parents"] {
        fs::create_dir(dest.join(folder))?;
    }
    for entry in entries() {
        entry.save(dest)?;
    }
    let plank = output(&["dconf", "dump", "/net/launchpad/plank/"])
        .ok_or_else(|| io::Error::other("не удалось сохранить настройки Plank через dconf"))?;
    std::fs::write(dest.join("plank.dconf"), plank)?;
    let shell_config = config_path();
    save_config_path(dest, &shell_config)?;
    if shell_config.try_exists()? {
        std::fs::copy(&shell_config, dest.join("shell-config.toml"))?;
    } else {
        // An install-time snapshot can predate the first config file.
        // Preserve the effective defaults (or the known-good settings) so
        // the next apply after rollback cannot revive the later choices.
        let config = crate::config_store::config_store(shell_config).preview();
        fs::write(dest.join("shell-config.toml"), config.to_toml())?;
    }
    let paths = Paths::new();
    save_parent(dest, "autostart", &paths.autostart)?;
    notify::save(dest, &paths)?;
    let autostart = paths.autostart;
    let active = shell_enabled(&autostart)?;
    fs::write(
        dest.join("had/mimshel.desktop"),
        if active { "yes" } else { "no" },
    )?;
    let plank = autostart.join("plank.desktop");
    let saved = dest.join("files/plank.desktop");
    let had = match fs::symlink_metadata(&plank) {
        Ok(_) => {
            copy_entry(&plank, &saved)?;
            true
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    fs::write(
        dest.join("had/plank.desktop"),
        if had { "yes" } else { "no" },
    )?;
    let gtk = home().join(".config/gtk-4.0");
    let had = gtk.try_exists()? || gtk.is_symlink();
    fs::write(dest.join("had/gtk-4.0"), if had { "yes" } else { "no" })?;
    Ok(())
}

fn shell_enabled(autostart: &Path) -> io::Result<bool> {
    use crate::parts::{DAEMON_AUTOSTART, OLD_DAEMON_AUTOSTART};
    for name in [DAEMON_AUTOSTART, OLD_DAEMON_AUTOSTART] {
        let text = match fs::read_to_string(autostart.join(name)) {
            Ok(text) => text,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(e),
        };
        if is_managed(&text) && autostart_enabled(&text) {
            return Ok(true);
        }
    }
    Ok(false)
}

fn autostart_enabled(text: &str) -> bool {
    let entry = mimshel_apps::entry::DesktopEntry::parse(text);
    !entry.boolean("Hidden")
        && entry.string("X-GNOME-Autostart-enabled").as_deref() != Some("false")
}

pub(crate) fn copy_entry(from: &Path, to: &Path) -> io::Result<()> {
    let kind = from.symlink_metadata()?.file_type();
    if kind.is_symlink() {
        std::os::unix::fs::symlink(fs::read_link(from)?, to)?;
    } else if kind.is_file() {
        fs::copy(from, to)?;
    } else {
        return Err(invalid());
    }
    Ok(())
}

fn restore_plank_entry(
    src: &Path,
    autostart: &Path,
    dry: bool,
    step: &impl Fn(&str),
) -> io::Result<()> {
    let target = autostart.join("plank.desktop");
    let saved = src.join("files/plank.desktop");
    if read(&src.join("had/plank.desktop")).trim() == "no" {
        step("убрать автозапуск Plank (его не было)");
        if !dry {
            remove_file(&target)?;
        }
    } else if saved.is_symlink() || saved.try_exists()? {
        step("вернуть сохранённый автозапуск Plank");
        if !dry {
            replace_entry(&saved, &target)?;
        }
    } else {
        step("⚠ Старая копия не содержит файл автозапуска Plank. Проверьте plank.desktop");
    }
    Ok(())
}

pub(crate) fn replace_entry(saved: &Path, path: &Path) -> io::Result<()> {
    let parent = path.parent().ok_or_else(invalid)?;
    fs::create_dir_all(parent)?;
    let temp = tempfile::tempdir_in(parent)?;
    let staged = temp.path().join("entry");
    copy_entry(saved, &staged)?;
    fs::rename(staged, path)
}

// Resolve existing ancestors even when the file or an entire settings
// directory has not been created yet. A dangling ancestor is ambiguous.
fn resolved_dir(path: &Path) -> io::Result<PathBuf> {
    let path = std::path::absolute(path)?;
    for dir in path.ancestors() {
        match dir.canonicalize() {
            Ok(mut real) if real.is_dir() => {
                real.extend(path.strip_prefix(dir).map_err(|_| invalid())?.components());
                return Ok(real);
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound && !dir.is_symlink() => continue,
            Err(e) => return Err(e),
            _ => return Err(invalid()),
        }
    }
    Err(invalid())
}

fn save_parent(root: &Path, name: &str, dir: &Path) -> io::Result<()> {
    fs::write(
        root.join("parents").join(name),
        resolved_dir(dir)?.as_os_str().as_encoded_bytes(),
    )
}

fn check_parent(root: &Path, name: &str, dir: &Path) -> io::Result<()> {
    if read(&root.join("version")) == "3" {
        let saved = fs::read(root.join("parents").join(name))?;
        let current = resolved_dir(dir)?;
        if current.as_os_str().as_encoded_bytes() != saved {
            return Err(io::Error::other(format!(
                "Изменился каталог {}. В копии {}, сейчас {}. Откат остановлен",
                dir.display(),
                String::from_utf8_lossy(&saved),
                current.display()
            )));
        }
    } else if dir.ancestors().any(Path::is_symlink) {
        return Err(io::Error::other(format!(
            "Старая копия не хранит назначение каталога {}",
            dir.display()
        )));
    }
    Ok(())
}

fn config_path() -> PathBuf {
    mimshel_core::config::path()
        .unwrap_or_else(|| mimshel_core::names::dir_in(&home().join(".config")).join("config.toml"))
}

fn config_destination(path: &Path) -> io::Result<(PathBuf, PathBuf)> {
    let link = if path.is_symlink() {
        fs::read_link(path)?
    } else {
        PathBuf::new()
    };
    let target = crate::config_store::write_path(&std::path::absolute(path)?)?;
    let dir = resolved_dir(target.parent().ok_or_else(invalid)?)?;
    Ok((link, dir.join(target.file_name().ok_or_else(invalid)?)))
}

fn save_config_path(root: &Path, path: &Path) -> io::Result<()> {
    save_parent(
        root,
        "shell-config",
        std::path::absolute(path)?.parent().ok_or_else(invalid)?,
    )?;
    let (link, target) = config_destination(path)?;
    fs::write(
        root.join("config-link"),
        link.as_os_str().as_encoded_bytes(),
    )?;
    fs::write(
        root.join("config-target"),
        target.as_os_str().as_encoded_bytes(),
    )
}

// Only the live, checked path can become a write destination. The snapshot
// records the link spelling and final destination solely for comparison.
fn checked_config_target(root: &Path, path: &Path) -> io::Result<PathBuf> {
    check_parent(
        root,
        "shell-config",
        std::path::absolute(path)?.parent().ok_or_else(invalid)?,
    )?;
    let (link, target) = config_destination(path)?;
    if read(&root.join("version")) == "3" {
        let saved = fs::read(root.join("config-target"))?;
        if link.as_os_str().as_encoded_bytes() != fs::read(root.join("config-link"))?
            || target.as_os_str().as_encoded_bytes() != saved
        {
            return Err(io::Error::other(format!(
                "Изменилось назначение {}. В копии {}, сейчас {}. Откат остановлен",
                path.display(),
                String::from_utf8_lossy(&saved),
                target.display()
            )));
        }
    } else if !link.as_os_str().is_empty() {
        return Err(io::Error::other(format!(
            "Старая копия не хранит назначение ссылки {}",
            path.display()
        )));
    }
    Ok(target)
}

// A root link is part of the settings. Keep its exact spelling (including
// relative and dangling links), independently of any recoverable data.
struct Entry {
    name: &'static str,
    path: PathBuf,
    tree: bool,
}

fn trees() -> [Entry; 2] {
    [
        Entry {
            name: "xfconf",
            path: xfconf_dir(),
            tree: true,
        },
        Entry {
            name: "plank-config",
            path: home().join(".config/plank"),
            tree: true,
        },
    ]
}

fn kept_files() -> [Entry; 4] {
    [
        ("shortcut-keys", crate::shortcuts::path()),
        ("window-keys", crate::window_keys::marker()),
        ("mimeapps.list", home().join(".config/mimeapps.list")),
        (
            "cursor-index.theme",
            home().join(".local/share/icons/default/index.theme"),
        ),
    ]
    .map(|(name, path)| Entry {
        name,
        path,
        tree: false,
    })
}

fn entries() -> impl Iterator<Item = Entry> {
    trees().into_iter().chain(kept_files())
}

impl Entry {
    fn data(&self, root: &Path) -> PathBuf {
        if self.tree {
            root.join(self.name)
        } else {
            root.join("files").join(self.name)
        }
    }

    fn save(&self, root: &Path) -> io::Result<()> {
        save_parent(root, self.name, self.path.parent().ok_or_else(invalid)?)?;
        let marker = root.join("had").join(self.name);
        let kind = match self.path.symlink_metadata() {
            Ok(m) => m.file_type(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return fs::write(marker, "no"),
            Err(e) => return Err(e),
        };
        let source = if kind.is_symlink() {
            copy_entry(&self.path, &root.join("links").join(self.name))?;
            let resolved = match self.path.canonicalize() {
                Ok(p) => p,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    return fs::write(marker, "dangling");
                }
                Err(e) => return Err(e),
            };
            fs::write(
                root.join("resolved").join(self.name),
                resolved.as_os_str().as_encoded_bytes(),
            )?;
            resolved
        } else {
            self.path.clone()
        };
        let meta = source.symlink_metadata()?;
        if self.tree && meta.is_dir() {
            // Do not recurse into the backup currently being built.
            let canonical = source.canonicalize()?;
            if root.canonicalize()?.starts_with(&canonical)
                || self
                    .path
                    .parent()
                    .ok_or_else(invalid)?
                    .canonicalize()?
                    .starts_with(&canonical)
            {
                return Err(invalid());
            }
            copy_tree(&source, &self.data(root))?;
        } else if !self.tree && meta.is_file() {
            copy_entry(&source, &self.data(root))?;
        } else {
            return Err(io::Error::other(format!(
                "Неожиданный тип настроек {}",
                self.path.display()
            )));
        }
        fs::write(marker, if kind.is_symlink() { "link" } else { "yes" })
    }

    fn validate(&self, src: &Path) -> io::Result<()> {
        let mark = fs::read_to_string(src.join("had").join(self.name))?;
        match mark.as_str() {
            "no" => return Ok(()),
            "link" | "dangling" => {
                fs::read_link(src.join("links").join(self.name))?;
                if mark == "dangling" {
                    return Ok(());
                }
                if !src
                    .join("resolved")
                    .join(self.name)
                    .symlink_metadata()?
                    .is_file()
                {
                    return Err(invalid());
                }
            }
            "yes" => {}
            _ => return Err(invalid()),
        }
        let m = self.data(src).symlink_metadata()?;
        if (self.tree && m.is_dir()) || (!self.tree && m.is_file()) {
            Ok(())
        } else {
            Err(invalid())
        }
    }

    fn preflight(&self, src: &Path) -> io::Result<()> {
        check_parent(src, self.name, self.path.parent().ok_or_else(invalid)?)?;
        if !matches!(read(&src.join("version")).as_str(), "2" | "3")
            && self.path.is_symlink()
            && (self.tree || src.join("had").join(self.name).try_exists()?)
        {
            return Err(io::Error::other(format!(
                "Старая копия не хранит назначение ссылки {}. Проверьте её перед откатом",
                self.path.display()
            )));
        }
        Ok(())
    }

    fn restore(&self, src: &Path, dry: bool, step: &impl Fn(&str)) -> io::Result<()> {
        self.preflight(src)?;
        let data = self.data(src);
        let path = &self.path;
        if self.tree {
            // Previous releases used fixed scratch names. A sibling may be
            // the user's only remaining copy. List it, never remove it.
            let name = path.file_name().ok_or_else(invalid)?.to_string_lossy();
            for tag in ["new", "old"] {
                let sibling = path.with_file_name(format!(".{name}.mimshel-{tag}"));
                if sibling.is_symlink() || sibling.try_exists()? {
                    step(&format!(
                        "⚠ Сохранён соседний путь {}. Проверьте его вручную",
                        sibling.display()
                    ));
                }
            }
        }
        let marker = src.join("had").join(self.name);
        let mark = match fs::read_to_string(marker) {
            Ok(mark) => mark,
            // Older backups kept the trees without availability markers.
            Err(e) if e.kind() == io::ErrorKind::NotFound && self.tree => {
                if data.is_dir() {
                    "yes".into()
                } else {
                    "no".into()
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        let restore_data = |dst: &Path| {
            if !self.tree {
                replace_entry(&data, dst)
            } else {
                replace_tree(&data, dst)
            }
        };
        match mark.trim() {
            "yes" => {
                step(&format!("вернуть {}", path.display()));
                if !dry {
                    restore_data(path)?;
                }
            }
            "link" | "dangling" => {
                let link = src.join("links").join(self.name);
                let target = fs::read_link(&link)?;
                step(&format!(
                    "вернуть ссылку {} → {}",
                    path.display(),
                    target.display()
                ));
                // Never use a saved absolute path as a write destination.
                // Restore contents only through a still matching live link.
                if mark == "link"
                    && fs::read_link(path).ok().as_ref() == Some(&target)
                    && let Ok(current) = path.canonicalize()
                    && current.as_os_str().as_encoded_bytes()
                        == fs::read(src.join("resolved").join(self.name))?
                {
                    if !dry {
                        restore_data(&current)?;
                    }
                } else if !dry {
                    if self.tree && path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
                        replace_tree(&link, path)?;
                    } else {
                        replace_entry(&link, path)?;
                    }
                }
            }
            "no" if self.name == "xfconf" => {
                // A new profile can contain files created by other applications.
                if path.is_dir() {
                    step("В копии нет каталога Xfce. Позже созданные файлы останутся на месте");
                }
            }
            "no" if path.is_symlink() || path.try_exists()? => {
                step(&format!("убрать {} (его не было)", path.display()));
                if !dry {
                    if self.tree {
                        remove_tree(path)?;
                    } else {
                        remove_file(path)?;
                    }
                }
            }
            "no" => {}
            _ => return Err(invalid()),
        }
        Ok(())
    }
}

/// Копия по началу имени (`None` — самая первая).
pub fn find(prefix: Option<&str>) -> Option<PathBuf> {
    select(prefix).ok()
}

pub fn select(prefix: Option<&str>) -> io::Result<PathBuf> {
    let path = candidates(&backup_dir())?
        .into_iter()
        .find(|b| {
            prefix.is_none_or(|p| {
                b.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with(p))
            })
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "Нет такой копии. Список: mimshel backups",
            )
        })?;
    validate(&path).map_err(|e| {
        io::Error::new(
            e.kind(),
            format!(
                "Копия {} недоступна ({e}). Выберите исправную копию по имени из mimshel backups",
                path.display()
            ),
        )
    })?;
    Ok(path)
}

/// Вернуть настройки из копии `src`. `dry` — только рассказать, что будет
/// сделано. Перед откатом сохраняется копия «before-restore».
pub fn restore(src: &Path, dry: bool) -> std::io::Result<()> {
    if dry {
        return mimshel_core::names::preview(|| restore_inner(src, true));
    }
    restore_inner(src, false)
}

fn restore_inner(src: &Path, dry: bool) -> io::Result<()> {
    validate_layout(src)?;
    let saved_config = saved_config(src)?;
    let paths = Paths::new();
    check_parent(src, "autostart", &paths.autostart)?;
    if saved_config.is_some() {
        checked_config_target(src, &config_path())?;
    }
    let [xfconf, plank_dir] = trees();
    let files = kept_files();
    // Old snapshots followed root symlinks. Check for ambiguity before
    // saving a new backup, changing shortcuts or stopping the desktop.
    for entry in [&xfconf, &plank_dir].into_iter().chain(&files) {
        entry.preflight(src)?;
    }
    let step = |what: &str| println!("{}{what}", if dry { "  будет: " } else { "▶ " });
    let name = src.file_name().unwrap_or_default().to_string_lossy();
    step(&format!(
        "копия текущих настроек «before-restore», затем откат к {name}"
    ));
    if !dry {
        make("before-restore")?;
    }
    // Both the ownership marker and the preferred shortcuts must still
    // describe the *current* profile while clearing its window bindings.
    if crate::window_keys::active() {
        step("убрать текущие сочетания Mimshel для размещения окон");
        if !dry {
            crate::window_keys::set(false).map_err(io::Error::other)?;
        }
    }
    step("остановить панель Xfce, Plank и xfconfd");
    if !dry {
        run(&["xfce4-panel", "--quit"]);
        kill("plank");
        kill("xfconfd");
    }
    xfconf.restore(src, dry, &step)?;
    step("вернуть настройки Plank (dconf и значки)");
    if !dry {
        let dump = fs::read_to_string(src.join("plank.dconf"))?;
        if !run(&["dconf", "reset", "-f", "/net/launchpad/plank/"]) {
            return Err(io::Error::other("не удалось сбросить настройки Plank"));
        }
        if !dump.trim().is_empty() {
            load_dconf(&dump)?;
        }
    }
    plank_dir.restore(src, dry, &step)?;
    for entry in files {
        entry.restore(src, dry, &step)?;
    }
    check_parent(src, "autostart", &paths.autostart)?;
    // Не удаляем ~/.config/gtk-4.0: пользователь мог создать в ней файлы
    // после резервной копии. Убираем только подтверждённые ссылки Shell.
    for link in crate::gtk_links::owned_links() {
        step(&format!("убрать свою ссылку GTK4 {}", link.display()));
    }
    if !dry {
        crate::gtk_links::cleanup()?;
    }
    if crate::gtk_fixes::present() {
        step("убрать поправки Mimshel из ~/.config/gtk-3.0/gtk.css");
        if !dry {
            crate::gtk_fixes::cleanup()?;
        }
    }
    for f in managed(&[&paths.applications, &paths.autostart]) {
        if f == paths.autostart.join(notify::NAME) {
            continue;
        }
        step(&format!("удалить созданный ярлык {}", f.display()));
        if !dry {
            remove_file(&f)?;
        }
    }
    if let Some(text) = &saved_config {
        step("вернуть файл настроек Mimshel");
        if !dry {
            // The file every command reads (MIMSHEL_CONFIG, XDG_CONFIG_HOME).
            crate::config_store::config_store(config_path())
                .restore(text, |path| checked_config_target(src, path))?;
        }
    }
    step("остановить xss-lock и службу Mimshel, вернуть xfce4-notifyd и заставку Xfce");
    if !dry {
        kill("xss-lock");
        kill_daemon();
        run(&["systemctl", "--user", "unmask", "xfce4-notifyd.service"]);
        let service = crate::lock::screensaver_service();
        if crate::lock::is_screensaver_override(&read(&service)) {
            remove_file(&service)?;
            run(&[
                "dbus-send",
                "--session",
                "--type=method_call",
                "--dest=org.freedesktop.DBus",
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus.ReloadConfig",
            ]);
        }
        spawn(&["xfce4-screensaver"]);
    }
    // Свои сочетания: Mimshel, прежний macos-look или rofi, поставленный нами.
    let ours = [
        paths.shell_bin.display().to_string(),
        crate::paths::shell_word(&paths.shell_bin),
        home().join(".local/bin/macos-look").display().to_string(),
        "rofi -show drun".to_string(),
    ];
    for key in SHORTCUTS
        .iter()
        .map(|s| crate::shortcuts::preferred(s.keys))
        .chain(
            crate::shortcuts::CAPTURE_KEYS
                .iter()
                .map(|(key, _, _)| crate::shortcuts::preferred(key)),
        )
    {
        let prop = format!("/commands/custom/{key}");
        if xget("xfce4-keyboard-shortcuts", &prop)
            .is_some_and(|c| ours.iter().any(|o| c.starts_with(o.as_str())))
        {
            step(&format!("сбросить сочетание {key}"));
            if !dry {
                xreset("xfce4-keyboard-shortcuts", &prop);
            }
        }
    }
    let lock_keys = crate::shortcuts::preferred(crate::lock::LOCK_SHORTCUT);
    let lock_prop = format!("/commands/custom/{lock_keys}");
    if xget("xfce4-keyboard-shortcuts", &lock_prop).as_deref()
        == Some(crate::lock::LOCK_SHORTCUT_COMMAND)
    {
        step(&format!("сбросить сочетание {lock_keys}"));
        if !dry {
            xreset("xfce4-keyboard-shortcuts", &lock_prop);
        }
    }
    for what in crate::terminal::owned() {
        step(&what);
    }
    if !dry {
        crate::terminal::cleanup()?;
    }
    // Login screen (LightDM): our slick-greeter.conf plus the files under
    // /usr/local/share. Without a terminal `undo` only prints the sudo
    // command and the restore continues.
    if crate::greeter::is_ours(&read(Path::new(crate::greeter::CONF))) {
        step("вернуть исходный конфиг экрана входа (LightDM)");
        for p in crate::greeter::installed_paths() {
            step(&format!("удалить {p}"));
        }
        if !dry && let Err(e) = crate::greeter::undo() {
            println!("⚠ Экран входа в систему не откачен: {e}");
        }
    }
    // A copy made while Mimshel's parts were on (every `before-restore`
    // copy, a `mimshel backup` taken last week) holds Xfce settings that say
    // «no Xfce panel, no xfdesktop at login» and a config with the parts on.
    // Everything of ours was just removed, so such a copy is finished by
    // applying its own settings again: the autostart, the launchers and the
    // lock come back. Left as it was, the next login showed bare windows.
    // Older backups only carried the configuration. New ones distinguish
    // a pending --no-apply choice from an actually installed autostart.
    let with_shell = restored_config(src, saved_config.as_deref());
    match &with_shell {
        Some(_) => step(
            "перезапустить настройки и окна Xfce; копия снята с включённым Mimshel — \
             применить её настройки заново (mimshel apply)",
        ),
        None => step("перезапустить настройки, окна, рабочий стол и панель Xfce"),
    }
    check_parent(src, "autostart", &paths.autostart)?;
    restore_plank_entry(src, &paths.autostart, dry, &step)?;
    let apply_notify = notify::restore(src, &paths, dry, &step)?;
    let mut reapplied = Ok(());
    if !dry {
        spawn(&["xfsettingsd", "--replace"]);
        spawn(&["xfwm4", "--replace"]);
        match &with_shell {
            Some(config) => {
                // Plank's settings, launchers and autostart are already
                // restored. Rebuilding the dock would replace all three.
                let parts: Vec<_> = crate::parts::APPLY_PARTS
                    .iter()
                    .copied()
                    .filter(|&part| part != "dock" && (apply_notify || part != "notify"))
                    .collect();
                reapplied = crate::parts::apply(config, &parts).map_err(|e| {
                    io::Error::other(format!(
                        "Настройки из копии применены не полностью. Повторите mimshel apply. {e}"
                    ))
                });
            }
            None => {
                spawn(&["xfdesktop", "--reload"]);
                spawn(&["xfce4-panel"]);
            }
        }
        let plank = paths.autostart.join("plank.desktop");
        if with_shell.as_ref().is_none_or(|config| !config.dock)
            && plank.try_exists()?
            && autostart_enabled(&fs::read_to_string(plank)?)
            && !running("plank")
        {
            if crate::sys::which("plank").is_none() {
                return reapplied.and(Err(io::Error::other("Plank не установлен")));
            }
            spawn(&["plank"]);
        }
    }
    reapplied
}

fn restored_config(src: &Path, text: Option<&str>) -> Option<Config> {
    text.map(Config::from_toml).filter(|config| {
        config.shell_needed() && read(&src.join("had/mimshel.desktop")).trim() != "no"
    })
}

/// Свои ярлыки (с пометкой Mimshel или прежней macos-look) в этих папках.
fn managed(dirs: &[&Path]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = dirs
        .iter()
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "desktop"))
        .filter(|p| is_managed(&read(p)))
        .collect();
    out.sort();
    out
}

fn load_dconf(dump: &str) -> io::Result<()> {
    use std::io::Write;
    let mut child = crate::sys::command("dconf")
        .args(["load", "/net/launchpad/plank/"])
        .stdin(std::process::Stdio::piped())
        .spawn()?;
    let result = child
        .stdin
        .take()
        .ok_or_else(invalid)?
        .write_all(dump.as_bytes());
    let status = child.wait()?;
    result?;
    if !status.success() {
        return Err(io::Error::other("не удалось восстановить настройки Plank"));
    }
    Ok(())
}

/// Скопировать папку целиком (ссылки — ссылками). Нет папки — нечего копировать.
fn copy_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    if !src.try_exists()? {
        return Ok(());
    }
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let (from, to) = (entry.path(), dst.join(entry.file_name()));
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(&from)?, &to)?;
        } else if kind.is_dir() {
            copy_tree(&from, &to)?;
        } else {
            std::fs::copy(&from, &to)?;
        }
    }
    Ok(())
}

/// Replace folder `dst` with a copy of `src` (no `src` — just remove `dst`).
///
/// All or nothing: the copy is built next to `dst` first, then swapped in by
/// renames on the same file system. If copying fails, `dst` is untouched; if
/// the swap fails, the old `dst` is put back.
fn replace_tree(src: &Path, dst: &Path) -> io::Result<()> {
    let parent = dst.parent().ok_or_else(invalid)?;
    fs::create_dir_all(parent)?;
    let temp = tempfile::tempdir_in(parent)?;
    let new = temp.path().join("new");
    let old = temp.path().join("old");
    match src.symlink_metadata() {
        Ok(m) if m.is_symlink() => copy_entry(src, &new)?,
        Ok(m) if m.is_dir() => copy_tree(src, &new)?,
        Ok(_) => return Err(invalid()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return remove_tree(dst),
        Err(e) => return Err(e),
    }
    let moved = match fs::rename(dst, &old) {
        Ok(()) => true,
        Err(e) if e.kind() == io::ErrorKind::NotFound => false,
        Err(e) => return Err(e),
    };
    if let Err(e) = fs::rename(&new, dst) {
        if moved && let Err(rollback) = fs::rename(&old, dst) {
            // Even a failed rollback must not discard the only live copy.
            let _ = temp.keep();
            return Err(io::Error::other(format!(
                "Не удалось восстановить {} ({e}, {rollback}). Прежние данные в {}",
                dst.display(),
                old.display()
            )));
        }
        return Err(e);
    }
    Ok(())
}

fn remove_tree(path: &Path) -> std::io::Result<()> {
    if path.is_symlink() || path.is_file() {
        return remove_file(path);
    }
    match std::fs::remove_dir_all(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn remove_file(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn only_complete_backups_can_be_restored() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let sample = |d: &Path| -> io::Result<()> {
            fs::create_dir_all(d.join("had"))?;
            fs::create_dir_all(d.join("files"))?;
            fs::create_dir(d.join("notify"))?;
            fs::write(d.join("notify/absent"), "")?;
            fs::create_dir(d.join("parents"))?;
            for name in entries()
                .map(|e| e.name)
                .chain(["autostart", "shell-config"])
            {
                save_parent(d, name, root)?;
            }
            fs::write(d.join("config-target"), "/config.toml")?;
            fs::write(d.join("config-link"), "")?;
            fs::write(d.join("plank.dconf"), "")?;
            fs::write(d.join("shell-config.toml"), "")?;
            for key in [
                "gtk-4.0",
                "plank.desktop",
                "mimeapps.list",
                "cursor-index.theme",
                "shortcut-keys",
                "window-keys",
                "xfconf",
                "plank-config",
            ] {
                fs::write(d.join("had").join(key), "no")?;
            }
            Ok(())
        };
        let result = publish(root, "1", "failed", |d| {
            sample(d)?;
            Err(invalid())
        });
        assert!(result.is_err());
        assert_eq!(fs::read_dir(root).unwrap().count(), 0);
        fs::create_dir(root.join("0-incomplete")).unwrap();
        assert!(restore(&root.join("0-incomplete"), true).is_err());
        sample(&root.join(".pending-crash")).unwrap();
        let a = publish(root, "2", "daily", sample).unwrap();
        let b = publish(root, "2", "daily", sample).unwrap();
        assert_ne!(a, b);
        assert_eq!(list_in(root), [a.clone(), b.clone()]);
        fs::write(a.join("plank.dconf"), "corrupted").unwrap();
        assert_eq!(list_in(root), [b]);
        let old = root.join("1-old");
        sample(&old).unwrap();
        for key in ["shortcut-keys", "window-keys", "xfconf", "plank-config"] {
            fs::remove_file(old.join("had").join(key)).unwrap();
        }
        assert!(validate(&old).is_ok());
        fs::write(old.join("version"), "1").unwrap();
        fs::write(old.join("sha256"), digest(&old).unwrap()).unwrap();
        assert!(validate(&old).is_ok());
        fs::write(old.join("had/mimeapps.list"), "yes").unwrap();
        fs::write(old.join("sha256"), digest(&old).unwrap()).unwrap();
        assert!(validate(&old).is_err());
    }

    #[test]
    fn a_copy_tells_whether_the_shell_was_on() {
        let t = Temp(std::env::temp_dir().join(format!("shell-backup-cfg-{}", std::process::id())));
        std::fs::create_dir_all(&t.0).unwrap();
        // No settings in the copy (the first one, plain Xfce).
        assert!(restored_config(&t.0, None).is_none());
        assert!(restored_config(&t.0, Some("[parts]\ndock = \"plank\"\n")).is_none());
        let on = Some("[parts]\ndock = \"mimshel\"\n");
        assert!(restored_config(&t.0, on).is_some());
        fs::create_dir_all(t.0.join("had")).unwrap();
        fs::write(t.0.join("had/mimshel.desktop"), "no").unwrap();
        assert!(restored_config(&t.0, on).is_none());
    }

    #[test]
    fn copy_replace_and_managed() {
        let t = Temp(std::env::temp_dir().join(format!("shell-backup-{}", std::process::id())));
        let src = t.0.join("src");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("a.xml"), "A").unwrap();
        std::fs::write(src.join("sub/b.xml"), "B").unwrap();
        std::os::unix::fs::symlink("a.xml", src.join("link")).unwrap();
        let dst = t.0.join("dst");
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(dst.join("old.xml"), "лишний").unwrap();
        replace_tree(&src, &dst).unwrap();
        assert_eq!(std::fs::read_to_string(dst.join("sub/b.xml")).unwrap(), "B");
        assert!(!dst.join("old.xml").exists(), "лишнее убрано");
        assert_eq!(
            std::fs::read_link(dst.join("link")).unwrap(),
            Path::new("a.xml")
        );
        // Нет исходной папки — копировать нечего, ошибки нет.
        copy_tree(&t.0.join("нет"), &t.0.join("x")).unwrap();
        assert!(!t.0.join("x").exists());

        let apps = t.0.join("apps");
        std::fs::create_dir_all(&apps).unwrap();
        std::fs::write(
            apps.join("ours.desktop"),
            "[Desktop Entry]\nX-Macos-Look=true\n",
        )
        .unwrap();
        std::fs::write(apps.join("user.desktop"), "[Desktop Entry]\n").unwrap();
        std::fs::write(apps.join("note.txt"), "X-Macos-Look=true").unwrap();
        assert_eq!(managed(&[&apps]), [apps.join("ours.desktop")]);
        remove_tree(&t.0.join("нет")).unwrap();
        remove_file(&t.0.join("нет")).unwrap();
    }

    #[test]
    fn replace_failure_keeps_old_folder() {
        let t = Temp(std::env::temp_dir().join(format!("shell-replace-{}", std::process::id())));
        let src = t.0.join("src");
        std::fs::create_dir_all(src.join("sub")).unwrap();
        std::fs::write(src.join("a.xml"), "A").unwrap();
        // A socket cannot be copied: the copy fails halfway through.
        let _sock = std::os::unix::net::UnixListener::bind(src.join("sub/sock")).unwrap();
        let dst = t.0.join("dst");
        std::fs::create_dir_all(&dst).unwrap();
        std::fs::write(dst.join("old.xml"), "OLD").unwrap();

        assert!(replace_tree(&src, &dst).is_err());
        assert_eq!(std::fs::read_to_string(dst.join("old.xml")).unwrap(), "OLD");
        assert!(!dst.join("a.xml").exists(), "nothing half-copied into dst");
        let mut left: Vec<_> = std::fs::read_dir(&t.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["dst", "src"], "no staging folders left behind");
    }

    #[test]
    fn replace_into_missing_and_from_missing() {
        let t = Temp(std::env::temp_dir().join(format!("shell-replace2-{}", std::process::id())));
        let src = t.0.join("src");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("a.xml"), "A").unwrap();
        // No dst yet — it appears.
        let dst = t.0.join("dst");
        replace_tree(&src, &dst).unwrap();
        assert_eq!(std::fs::read_to_string(dst.join("a.xml")).unwrap(), "A");
        // Stale staging folders from an interrupted run do not get in the way.
        std::fs::create_dir_all(t.0.join(".dst.mimshel-new/junk")).unwrap();
        std::fs::create_dir_all(t.0.join(".dst.mimshel-old")).unwrap();
        replace_tree(&src, &dst).unwrap();
        assert!(t.0.join(".dst.mimshel-new/junk").exists());
        assert!(t.0.join(".dst.mimshel-old").exists());
        // No src — dst is removed, as before.
        replace_tree(&t.0.join("нет"), &dst).unwrap();
        assert!(!dst.exists());
    }
}
