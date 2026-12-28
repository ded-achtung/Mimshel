//! Keep the user's autostart entry across repeated apply, disable and rollback.
use super::{copy_entry, invalid, remove_file, replace_entry};
use crate::{paths::Paths, sys::MANAGED_MARK};
use std::{fs, io, path::Path};

pub(crate) const NAME: &str = "xfce4-notifyd.desktop";
const ORIGINAL: &str = "notify-original";

fn mask() -> String {
    format!("[Desktop Entry]\nType=Application\nName=xfce4-notifyd\nHidden=true\n{MANAGED_MARK}\n")
}

// A link to an identical file still belongs to the user.
fn owned(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(m) => Ok(m.is_file() && fs::read(path)? == mask().as_bytes()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

fn capture(path: &Path, dir: &Path) -> io::Result<()> {
    match path.symlink_metadata() {
        Ok(_) => copy_entry(path, &dir.join("entry")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => fs::write(dir.join("absent"), ""),
        Err(e) => Err(e),
    }
}

fn entry(dir: &Path) -> io::Result<Option<std::path::PathBuf>> {
    let path = dir.join("entry");
    match path.symlink_metadata() {
        Ok(m) if (m.is_file() || m.is_symlink()) && !dir.join("absent").try_exists()? => {
            Ok(Some(path))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound && dir.join("absent").is_file() => Ok(None),
        _ => Err(invalid()),
    }
}

fn put_back(dir: &Path, path: &Path) -> io::Result<()> {
    match entry(dir)? {
        Some(file) => replace_entry(&file, path),
        None => remove_file(path),
    }
}

fn forget(dir: &Path) -> io::Result<()> {
    fs::remove_file(entry(dir)?.unwrap_or_else(|| dir.join("absent")))?;
    fs::remove_dir(dir)
}

pub(crate) fn apply(paths: &Paths, enable: bool) -> io::Result<()> {
    let path = paths.autostart.join(NAME);
    let original = paths.data.join(ORIGINAL);
    let ours = owned(&path)?;
    if enable {
        if ours {
            return Ok(());
        }
        if original.try_exists()? {
            return Err(io::Error::other(format!(
                "{} изменён вручную. Исходная запись в {}",
                path.display(),
                original.display()
            )));
        }
        fs::create_dir_all(&paths.autostart)?;
        fs::create_dir_all(&paths.data)?;
        let saved = tempfile::tempdir_in(&paths.data)?;
        capture(&path, saved.path())?;
        let temp = tempfile::NamedTempFile::new_in(&paths.autostart)?;
        fs::write(temp.path(), mask())?;
        fs::rename(saved.path(), &original)?;
        if let Err(e) = temp.persist(&path) {
            forget(&original)?;
            return Err(e.error);
        }
    } else if original.try_exists()? {
        if ours {
            put_back(&original, &path)?;
            forget(&original)?;
        } else {
            // Preserve both versions, including when a user removed the mask.
            let archive = tempfile::Builder::new()
                .prefix("notify-conflict-")
                .tempdir_in(&paths.data)?;
            fs::rename(&original, archive.path().join(ORIGINAL))?;
            eprintln!(
                "⚠ {} изменён вручную. Прежняя запись в {}",
                path.display(),
                archive.keep().display()
            );
        }
    } else if ours {
        // A mask installed by versions without a per-component snapshot.
        remove_file(&path)?;
    }
    Ok(())
}

pub(super) fn save(root: &Path, paths: &Paths) -> io::Result<()> {
    let dir = root.join("notify");
    fs::create_dir(&dir)?;
    capture(&paths.autostart.join(NAME), &dir)?;
    let original = paths.data.join(ORIGINAL);
    if original.try_exists()? {
        let saved = dir.join(ORIGINAL);
        fs::create_dir(&saved)?;
        if let Some(file) = entry(&original)? {
            copy_entry(&file, &saved.join("entry"))?;
        } else {
            fs::write(saved.join("absent"), "")?;
        }
    }
    Ok(())
}

pub(super) fn validate(root: &Path) -> io::Result<()> {
    let dir = root.join("notify");
    entry(&dir)?;
    if dir.join(ORIGINAL).try_exists()? {
        entry(&dir.join(ORIGINAL))?;
    }
    Ok(())
}

// Return whether it is safe for the final re-apply to install a mask.
pub(super) fn restore(
    root: &Path,
    paths: &Paths,
    dry: bool,
    step: &impl Fn(&str),
) -> io::Result<bool> {
    let dir = root.join("notify");
    let path = paths.autostart.join(NAME);
    let current = paths.data.join(ORIGINAL);
    if super::read(&root.join("version")) != "3" {
        step("В старой копии нет данных об автозапуске xfce4-notifyd");
        return Ok(false);
    }
    let saved = if owned(&dir.join("entry"))? {
        dir.join(ORIGINAL)
    } else {
        dir
    };
    if !saved.try_exists()? {
        step("Исходный автозапуск xfce4-notifyd неизвестен, оставляем его без изменений");
        return Ok(false);
    }
    if !owned(&path)? && (current.try_exists()? || path.is_symlink() || path.try_exists()?) {
        let same = match entry(&saved)? {
            Some(file) if file.is_symlink() => {
                fs::read_link(&path).ok() == Some(fs::read_link(file)?)
            }
            Some(file) if !path.is_symlink() && path.is_file() => {
                fs::read(&path)? == fs::read(file)?
            }
            _ => false,
        };
        if !same {
            step("⚠ Автозапуск xfce4-notifyd изменён вручную, сохраняем правку");
            if !dry && current.try_exists()? {
                apply(paths, false)?;
            }
            return Ok(false);
        }
    }
    step("вернуть автозапуск xfce4-notifyd");
    if !dry {
        put_back(&saved, &path)?;
        if current.try_exists()? {
            forget(&current)?;
        }
    }
    Ok(true)
}
