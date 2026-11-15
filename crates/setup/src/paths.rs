//! Где что лежит у Mimshel и что открывают сочетания клавиш и меню планеты.

use std::path::{Path, PathBuf};

use crate::sys::home;

/// Главное меню (значок планеты): (действие и имя ярлыка, подпись,
/// разделитель перед пунктом).
pub const APPLE_MENU: &[(&str, &str, bool)] = &[
    ("about", "Об этом компьютере", false),
    ("settings", "Системные настройки…", true),
    ("forcequit", "Принудительно завершить…", true),
    ("sleep", "Режим сна", true),
    ("restart", "Перезагрузить…", false),
    ("shutdown", "Выключить…", false),
    ("lock", "Заблокировать экран", true),
    ("logout", "Завершить сеанс…", false),
];

/// Папки и файлы Mimshel.
pub struct Paths {
    /// Свои данные: меню планеты, копии настроек, обои.
    pub data: PathBuf,
    pub themes: PathBuf,
    pub icons: PathBuf,
    pub autostart: PathBuf,
    pub applications: PathBuf,
    pub shell_bin: PathBuf,
}

impl Paths {
    pub fn new() -> Paths {
        let h = home();
        Paths {
            data: mimshel_core::names::dir_in(&h.join(".local/share")),
            themes: h.join(".themes"),
            icons: h.join(".local/share/icons"),
            autostart: h.join(".config/autostart"),
            applications: h.join(".local/share/applications"),
            shell_bin: h.join(".local/bin").join(mimshel_core::names::APP),
        }
    }

    /// Файл меню планеты по стандарту freedesktop (его читают своя строка
    /// меню и панель Xfce) и папка с его пунктами.
    pub fn main_menu(&self) -> PathBuf {
        self.data.join("apple.menu")
    }

    pub fn main_menu_items(&self) -> PathBuf {
        self.data.join("menu")
    }
}

impl Default for Paths {
    fn default() -> Paths {
        Paths::new()
    }
}

/// Сочетание клавиш, открывающее окно оболочки.
pub struct Shortcut {
    /// Клавиши, как их пишет xfconf.
    pub keys: &'static str,
    /// Часть в `[parts]`: кто показывает окно — Mimshel или rofi.
    pub part: &'static str,
    /// Команда Mimshel (`mimshel search`).
    pub command: &'static str,
}

/// Окно «Поиск».
pub const SEARCH_SHORTCUT: Shortcut = Shortcut {
    keys: "<Super>space",
    part: "search_panel",
    command: "search",
};

/// Окно «Программы» (и значок в доке).
pub const APPS_SHORTCUT: Shortcut = Shortcut {
    keys: "<Super>a",
    part: "apps_panel",
    command: "apps",
};

pub const SHORTCUTS: &[Shortcut] = &[SEARCH_SHORTCUT, APPS_SHORTCUT];

/// `path` as one word of a command line that a shell or GLib splits (the
/// lock command, keyboard shortcuts, Xfce helpers). A home folder with a
/// space in its name used to cut the program's path in two there. A path
/// of letters, digits and the usual punctuation stays as it is — so what
/// is already written on a machine does not change; anything else goes
/// into double quotes with the shell's four special characters escaped.
pub fn shell_word(path: &Path) -> String {
    let text = path.display().to_string();
    let plain = !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || "/._-+@:,".contains(c));
    if plain {
        return text;
    }
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// `path` as one word of the `Exec` line of a desktop file: quoted as
/// [`shell_word`] does, then with what the file format itself reads — a
/// backslash is written twice, a percent sign too (it starts a field code).
pub fn exec_word(path: &Path) -> String {
    shell_word(path).replace('\\', "\\\\").replace('%', "%%")
}

/// Команда для сочетания клавиш и значка окна: своя программа или, если
/// часть отдана прежней программе, rofi со списком программ.
pub fn shortcut_command(paths: &Paths, s: &Shortcut, shell: bool) -> String {
    if shell {
        format!("{} {}", shell_word(&paths.shell_bin), s.command)
    } else {
        "rofi -show drun".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_usual_path_is_written_as_it_is() {
        // What is on the machines already must stay the same text.
        for path in [
            "/home/ded/.local/bin/mimshel",
            "/home/Вася/.local/bin/mimshel",
            "/opt/mimshel-0.0.6+git/bin/mimshel",
        ] {
            assert_eq!(shell_word(Path::new(path)), path);
            assert_eq!(exec_word(Path::new(path)), path);
        }
    }

    #[test]
    fn a_path_with_a_space_stays_one_word() {
        let path = Path::new("/home/Ivan Petrov/.local/bin/mimshel");
        assert_eq!(shell_word(path), "\"/home/Ivan Petrov/.local/bin/mimshel\"");
        // The shell reads it back as one argument…
        for odd in [
            "/home/Ivan Petrov/.local/bin/mimshel",
            "/home/a$b/it's `here` \"now\"/back\\slash/mimshel",
            "/home/100%/mimshel",
        ] {
            let out = std::process::Command::new("sh")
                .args(["-c", &format!("printf %s {}", shell_word(Path::new(odd)))])
                .output()
                .unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout), odd);
        }
        // …and so does our own reader of `Exec` lines.
        let ctx = mimshel_apps::exec::Context {
            name: "Mimshel",
            icon: None,
            file: "/tmp/mimshel.desktop",
        };
        let args = mimshel_apps::exec::parse(&format!("{} folder %U", exec_word(path)), &ctx)
            .unwrap_or_default();
        assert_eq!(args, ["/home/Ivan Petrov/.local/bin/mimshel", "folder"]);
    }

    #[test]
    fn a_desktop_file_doubles_what_its_format_reads() {
        assert_eq!(
            exec_word(Path::new("/home/100%/back\\slash/mimshel")),
            "\"/home/100%%/back\\\\\\\\slash/mimshel\""
        );
    }

    #[test]
    fn commands_carry_the_quoted_path() {
        let paths = Paths {
            shell_bin: PathBuf::from("/home/Ivan Petrov/.local/bin/mimshel"),
            ..Paths::new()
        };
        assert_eq!(
            shortcut_command(&paths, &SEARCH_SHORTCUT, true),
            format!(
                "\"/home/Ivan Petrov/.local/bin/mimshel\" {}",
                SEARCH_SHORTCUT.command
            )
        );
        assert!(
            crate::parts::daemon_autostart_text(&paths)
                .contains("Exec=\"/home/Ivan Petrov/.local/bin/mimshel\" daemon\n")
        );
    }
}
