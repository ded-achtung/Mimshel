//! Резервные копии настроек и откат (`mimshel backup`, `mimshel backups`,
//! `mimshel restore`). Копии — в `~/.local/share/mimshel/backups`; прежняя папка
//! macos-look переезжает туда целиком, с самой первой копией «как было до
//! всего».
//!
//! В копии: настройки Xfce (xfconf), настройки и значки Plank, свой файл
//! настроек Mimshel и отметки, были ли автозапуск Plank и тема GTK4. Откат
//! возвращает их, убирает только свои ссылки GTK4, ярлыки и автозапуски со своей пометкой и
//! перезапускает части Xfce. A copy made with Mimshel's parts on is finished
//! by applying its own settings again (`parts::apply`).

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
    let mut all: Vec<PathBuf> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            !p.file_name()
                .is_some_and(|s| s.as_encoded_bytes().starts_with(b"."))
        })
        .filter(|p| validate(p).is_ok())
        .collect();
    all.sort();
    all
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
    fs::write(src.join("version"), "1")?;
    fs::write(src.join("sha256"), digest(src)?)?;
    validate(src)?;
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

fn validate(src: &Path) -> io::Result<()> {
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
    let modern = version.try_exists()? || checksum.try_exists()?;
    if modern
        && (fs::read_to_string(version)? != "1" || fs::read_to_string(checksum)? != digest(src)?)
    {
        return Err(invalid());
    }
    if modern || src.join("files").try_exists()? || src.join("had/mimeapps.list").try_exists()? {
        for (name, _) in kept_files() {
            // Backups predating configurable shortcuts have no marker.
            if matches!(name, "shortcut-keys" | "window-keys")
                && !src.join("had").join(name).try_exists()?
            {
                continue;
            }
            if mark(name)? && !src.join("files").join(name).is_file() {
                return Err(invalid());
            }
        }
    }
    Ok(())
}

fn save(dest: &Path) -> io::Result<()> {
    copy_tree(&xfconf_dir(), &dest.join("xfconf"))?;
    let plank = output(&["dconf", "dump", "/net/launchpad/plank/"])
        .ok_or_else(|| io::Error::other("не удалось сохранить настройки Plank через dconf"))?;
    std::fs::write(dest.join("plank.dconf"), plank)?;
    copy_tree(&home().join(".config/plank"), &dest.join("plank-config"))?;
    let shell_config = mimshel_core::config::path().unwrap_or_else(|| {
        mimshel_core::names::dir_in(&home().join(".config")).join("config.toml")
    });
    if shell_config.try_exists()? {
        std::fs::copy(&shell_config, dest.join("shell-config.toml"))?;
    }
    std::fs::create_dir_all(dest.join("had"))?;
    // Single files `apply` rewrites: the default programs (it makes our
    // file manager the one for folders) and the default cursor theme.
    std::fs::create_dir_all(dest.join("files"))?;
    for (name, path) in kept_files() {
        let had = path.try_exists()? && path.is_file();
        if had {
            std::fs::copy(&path, dest.join("files").join(name))?;
        }
        std::fs::write(dest.join("had").join(name), if had { "yes" } else { "no" })?;
    }
    for f in [
        Paths::new().autostart.join("plank.desktop"),
        home().join(".config/gtk-4.0"),
    ] {
        let had = f.try_exists()? || f.is_symlink();
        let name = f.file_name().unwrap_or_default();
        std::fs::write(dest.join("had").join(name), if had { "yes" } else { "no" })?;
    }
    Ok(())
}

/// Single files kept in a copy besides the settings trees: (name in the
/// copy, where the file lives).
fn kept_files() -> [(&'static str, PathBuf); 4] {
    [
        ("shortcut-keys", crate::shortcuts::path()),
        ("window-keys", crate::window_keys::marker()),
        ("mimeapps.list", home().join(".config/mimeapps.list")),
        (
            "cursor-index.theme",
            home().join(".local/share/icons/default/index.theme"),
        ),
    ]
}

/// Копия по началу имени (`None` — самая первая).
pub fn find(prefix: Option<&str>) -> Option<PathBuf> {
    let all = list();
    match prefix {
        None => all.into_iter().next(),
        Some(p) => all.into_iter().find(|b| {
            b.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with(p))
        }),
    }
}

/// Вернуть настройки из копии `src`. `dry` — только рассказать, что будет
/// сделано. Перед откатом сохраняется копия «before-restore».
pub fn restore(src: &Path, dry: bool) -> std::io::Result<()> {
    validate(src)?;
    let step = |what: &str| println!("{}{what}", if dry { "  будет: " } else { "▶ " });
    let name = src.file_name().unwrap_or_default().to_string_lossy();
    step(&format!(
        "копия текущих настроек «before-restore», затем откат к {name}"
    ));
    if !dry {
        make("before-restore")?;
    }
    step("остановить панель Xfce, Plank и xfconfd");
    if !dry {
        run(&["xfce4-panel", "--quit"]);
        kill("plank");
        kill("xfconfd");
    }
    if src.join("xfconf").is_dir() {
        step("вернуть настройки Xfce (xfconf)");
        if !dry {
            replace_tree(&src.join("xfconf"), &xfconf_dir())?;
        }
    }
    step("вернуть настройки Plank (dconf и значки)");
    if !dry {
        let dump = fs::read_to_string(src.join("plank.dconf"))?;
        if !run(&["dconf", "reset", "-f", "/net/launchpad/plank/"]) {
            return Err(io::Error::other("не удалось сбросить настройки Plank"));
        }
        if !dump.trim().is_empty() {
            load_dconf(&dump)?;
        }
        let plank = home().join(".config/plank");
        if src.join("plank-config").is_dir() {
            replace_tree(&src.join("plank-config"), &plank)?;
        } else {
            remove_tree(&plank)?;
        }
    }
    // Copies made before these files were kept have no mark for them: then
    // they are left as they are.
    for (name, path) in kept_files() {
        match read(&src.join("had").join(name)).trim() {
            "yes" => {
                step(&format!("вернуть {}", path.display()));
                if !dry {
                    if let Some(dir) = path.parent() {
                        std::fs::create_dir_all(dir)?;
                    }
                    std::fs::copy(src.join("files").join(name), &path)?;
                }
            }
            "no" if path.is_file() => {
                step(&format!("убрать {} (его не было)", path.display()));
                if !dry {
                    remove_file(&path)?;
                }
            }
            _ => {}
        }
    }
    let had = |name: &str| read(&src.join("had").join(name)).trim() != "no";
    let paths = Paths::new();
    if !had("plank.desktop") {
        step("убрать автозапуск Plank (его не было)");
        if !dry {
            remove_file(&paths.autostart.join("plank.desktop"))?;
        }
    }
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
        step(&format!("удалить созданный ярлык {}", f.display()));
        if !dry {
            remove_file(&f)?;
        }
    }
    if let Ok(text) = std::fs::read_to_string(src.join("shell-config.toml")) {
        step("вернуть файл настроек Mimshel");
        if !dry {
            // The file every command reads (MIMSHEL_CONFIG, XDG_CONFIG_HOME).
            let path = mimshel_core::config::path().unwrap_or_else(|| {
                mimshel_core::names::dir_in(&home().join(".config")).join("config.toml")
            });
            crate::sys::write_if_changed(&path, &text)?;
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
    if crate::window_keys::active() {
        step("убрать добавленные Mimshel сочетания для размещения окон");
        if !dry {
            crate::window_keys::set(false).map_err(std::io::Error::other)?;
        }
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
    let with_shell = restored_config(src).filter(Config::shell_needed);
    match &with_shell {
        Some(_) => step(
            "перезапустить настройки и окна Xfce; копия снята с включённым Mimshel — \
             применить её настройки заново (mimshel apply)",
        ),
        None => step("перезапустить настройки, окна, рабочий стол и панель Xfce"),
    }
    if !dry {
        spawn(&["xfsettingsd", "--replace"]);
        spawn(&["xfwm4", "--replace"]);
        match &with_shell {
            Some(config) => {
                crate::parts::apply(config, &[]).map_err(|e| {
                    io::Error::other(format!(
                        "Настройки из копии применены не полностью. Повторите mimshel apply. {e}"
                    ))
                })?;
            }
            None => {
                spawn(&["xfdesktop", "--reload"]);
                spawn(&["xfce4-panel"]);
                if paths.autostart.join("plank.desktop").exists() && !running("plank") {
                    spawn(&["plank"]);
                }
            }
        }
    }
    Ok(())
}

/// The Mimshel settings saved in the copy `src`, if it has any.
fn restored_config(src: &Path) -> Option<Config> {
    let text = std::fs::read_to_string(src.join("shell-config.toml")).ok()?;
    Some(Config::from_toml(&text))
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
fn replace_tree(src: &Path, dst: &Path) -> std::io::Result<()> {
    if !src.is_dir() {
        return remove_tree(dst);
    }
    let sibling = |tag: &str| {
        let name = dst.file_name().unwrap_or_default().to_string_lossy();
        dst.with_file_name(format!(".{name}.mimshel-{tag}"))
    };
    let (new, old) = (sibling("new"), sibling("old"));
    // Leftovers of an interrupted earlier run.
    remove_tree(&new)?;
    remove_tree(&old)?;
    if let Err(e) = copy_tree(src, &new) {
        let _ = remove_tree(&new);
        return Err(e);
    }
    let had_dst = dst.symlink_metadata().is_ok();
    if had_dst && let Err(e) = std::fs::rename(dst, &old) {
        let _ = remove_tree(&new);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&new, dst) {
        if had_dst {
            let _ = std::fs::rename(&old, dst);
        }
        let _ = remove_tree(&new);
        return Err(e);
    }
    // The new settings are in place; a leftover old copy is harmless.
    let _ = remove_tree(&old);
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
            fs::write(d.join("plank.dconf"), "")?;
            for key in [
                "gtk-4.0",
                "plank.desktop",
                "mimeapps.list",
                "cursor-index.theme",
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
        assert!(validate(&old).is_ok());
        fs::write(old.join("had/mimeapps.list"), "yes").unwrap();
        assert!(validate(&old).is_err());
    }

    #[test]
    fn a_copy_tells_whether_the_shell_was_on() {
        let t = Temp(std::env::temp_dir().join(format!("shell-backup-cfg-{}", std::process::id())));
        std::fs::create_dir_all(&t.0).unwrap();
        // No settings in the copy (the first one, plain Xfce).
        assert!(restored_config(&t.0).is_none());
        std::fs::write(t.0.join("shell-config.toml"), "[parts]\ndock = \"plank\"\n").unwrap();
        assert!(!restored_config(&t.0).unwrap().shell_needed());
        std::fs::write(
            t.0.join("shell-config.toml"),
            "[parts]\ndock = \"mimshel\"\n",
        )
        .unwrap();
        assert!(restored_config(&t.0).unwrap().shell_needed());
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
        assert!(!t.0.join(".dst.mimshel-new").exists());
        assert!(!t.0.join(".dst.mimshel-old").exists());
        // No src — dst is removed, as before.
        replace_tree(&t.0.join("нет"), &dst).unwrap();
        assert!(!dst.exists());
    }
}
