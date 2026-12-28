//! Список программ: обход папок `applications`, выбор ярлыка по его
//! идентификатору и отбор тех, что нужно показывать.

use std::collections::HashSet;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::entry::{DesktopEntry, Locale};
use crate::exec;

/// No real launcher is near this size; a bound for what is read whole.
const DESKTOP_FILE_MAX: u64 = 1024 * 1024;

/// Одна программа, готовая к показу и запуску.
#[derive(Debug, Clone, PartialEq)]
pub struct App {
    /// Идентификатор по стандарту: путь внутри `applications` с `-` вместо `/`,
    /// например `org.xfce.mousepad.desktop`.
    pub id: String,
    /// Откуда взят ярлык.
    pub path: PathBuf,
    /// Название на языке пользователя.
    pub name: String,
    /// Название без перевода (обычно английское) — чтобы находилось и по нему.
    pub name_untranslated: String,
    pub generic_name: Option<String>,
    pub comment: Option<String>,
    /// Слова для поиска: переведённые и исходные вместе.
    pub keywords: Vec<String>,
    pub categories: Vec<String>,
    /// Имя иконки в теме или путь к файлу.
    pub icon: Option<String>,
    /// Команда запуска, уже разобранная на аргументы.
    pub command: Vec<String>,
    /// Рабочая папка (`Path=`).
    pub working_dir: Option<PathBuf>,
    /// Запускать в терминале.
    pub terminal: bool,
    /// Класс окна программы — пригодится доку, чтобы узнавать её окна.
    pub startup_wm_class: Option<String>,
    /// `NoDisplay=true`: не показывать в окнах «Поиск» и «Программы». Доку такие
    /// ярлыки всё равно нужны (значок «Программы», окна служебных программ).
    pub no_display: bool,
    /// Программа просит мощную (дискретную) видеокарту: `PrefersNonDefaultGPU`
    /// по стандарту freedesktop или `X-KDE-RunOnDiscreteGpu`.
    pub prefers_dgpu: bool,
}

/// Где искать ярлыки и для кого.
#[derive(Debug, Clone)]
pub struct Settings {
    /// Папки `applications` в порядке важности: первая перекрывает остальные.
    pub dirs: Vec<PathBuf>,
    pub locale: Option<Locale>,
    /// Имена рабочего стола из XDG_CURRENT_DESKTOP (для OnlyShowIn/NotShowIn).
    pub desktops: Vec<String>,
    /// Папки, где ищутся программы из `TryExec`.
    pub path: Vec<PathBuf>,
    /// Идентификаторы ярлыков, скрытые из окон «Программы» и «Поиск» (`[apps] hide`).
    pub hide: Vec<String>,
    /// Названия программ: (идентификатор ярлыка, новое название) — `[apps] rename`.
    pub rename: Vec<(String, String)>,
}

impl Settings {
    /// Всё из переменных окружения сеанса (XDG_DATA_HOME, XDG_DATA_DIRS и т. д.).
    pub fn from_env() -> Settings {
        let var = |name| std::env::var(name).ok().filter(|v: &String| !v.is_empty());

        let mut data = Vec::new();
        match var("XDG_DATA_HOME") {
            Some(d) => data.push(PathBuf::from(d)),
            None => {
                if let Some(home) = var("HOME") {
                    data.push(Path::new(&home).join(".local/share"));
                }
            }
        }
        let system = var("XDG_DATA_DIRS").unwrap_or_else(|| "/usr/local/share:/usr/share".into());
        data.extend(
            system
                .split(':')
                .filter(|d| !d.is_empty())
                .map(PathBuf::from),
        );

        Settings {
            dirs: data.into_iter().map(|d| d.join("applications")).collect(),
            locale: Locale::from_env(),
            desktops: var("XDG_CURRENT_DESKTOP")
                .map(|d| d.split(':').map(String::from).collect())
                .unwrap_or_default(),
            path: var("PATH")
                .map(|p| std::env::split_paths(&p).collect())
                .unwrap_or_default(),
            hide: Vec::new(),
            rename: Vec::new(),
        }
    }
}

/// Читает все ярлыки и возвращает видимые программы, по алфавиту.
pub fn load(settings: &Settings) -> Vec<App> {
    let mut apps = load_all(settings);
    apps.retain(|a| !a.no_display);
    apps
}

/// То же, но вместе с ярлыками `NoDisplay=true` (для дока).
pub fn load_all(settings: &Settings) -> Vec<App> {
    let mut seen = HashSet::new();
    let mut apps = Vec::new();

    for dir in &settings.dirs {
        let mut files = Vec::new();
        collect_files(dir, &mut files);
        files.sort();
        for (id, path) in files {
            // Ярлык с тем же идентификатором из более важной папки уже решил судьбу
            // программы — даже если он её скрыл.
            if !seen.insert(id.clone()) {
                continue;
            }
            // A FIFO or a device named `*.desktop` would block or never end.
            if !std::fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= DESKTOP_FILE_MAX) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            if let Some(app) = make_app(id, path, &DesktopEntry::parse(&text), settings) {
                apps.push(app);
            }
        }
    }

    // Названия и скрытие из настроек (`[apps] rename`, `[apps] hide`) — в памяти,
    // без копий ярлыков: переименованное видно везде, скрытое остаётся доку.
    for app in &mut apps {
        if let Some((_, name)) = settings
            .rename
            .iter()
            .find(|(id, _)| id_matches(&app.id, id))
        {
            app.name = name.clone();
        }
        if settings.hide.iter().any(|id| id_matches(&app.id, id)) {
            app.no_display = true;
        }
    }

    apps.sort_by_cached_key(|a| (a.name.to_lowercase(), a.id.clone()));
    apps
}

/// Совпадает ли идентификатор ярлыка (`thunar.desktop`, `папка-app.desktop`)
/// с именем из настроек (`thunar`, `папка-app`).
fn id_matches(id: &str, name: &str) -> bool {
    id == name || id.strip_suffix(".desktop").is_some_and(|stem| stem == name)
}

/// The index and its watcher must agree on depth and on directory links.
/// Track only the active branch so independent aliases keep their XDG IDs.
pub(crate) fn walk(root: &Path, mut visit: impl FnMut(&Path, bool)) {
    fn descend(dir: &Path, parents: &mut Vec<(u64, u64)>, visit: &mut impl FnMut(&Path, bool)) {
        const DEPTH_MAX: usize = 6;
        if parents.len() > DEPTH_MAX {
            return;
        }
        let Ok(meta) = dir.metadata() else { return };
        let key = (meta.dev(), meta.ino());
        if !meta.is_dir() || parents.contains(&key) {
            return;
        }
        visit(dir, true);
        let Ok(read) = dir.read_dir() else { return };
        parents.push(key);
        for item in read.flatten() {
            let path = item.path();
            if path.is_dir() {
                descend(&path, parents, visit);
            } else if path.extension().is_some_and(|e| e == "desktop") {
                visit(&path, false);
            }
        }
        parents.pop();
    }
    descend(root, &mut Vec::new(), &mut visit);
}

fn collect_files(root: &Path, out: &mut Vec<(String, PathBuf)>) {
    walk(root, |path, dir| {
        if !dir && let Ok(rel) = path.strip_prefix(root) {
            out.push((rel.to_string_lossy().replace('/', "-"), path.to_owned()));
        }
    });
}

fn make_app(id: String, path: PathBuf, e: &DesktopEntry, s: &Settings) -> Option<App> {
    if e.string("Type").as_deref() != Some("Application") || e.boolean("Hidden") {
        return None;
    }

    let only = e.list("OnlyShowIn");
    if !only.is_empty() && !only.iter().any(|d| s.desktops.contains(d)) {
        return None;
    }
    if e.list("NotShowIn").iter().any(|d| s.desktops.contains(d)) {
        return None;
    }
    if let Some(try_exec) = e.string("TryExec")
        && !find_executable(&try_exec, &s.path)
    {
        return None;
    }

    let locale = s.locale.as_ref();
    let name = e.localized("Name", locale)?;
    let icon = e.string("Icon").filter(|i| !i.is_empty());
    let file = path.to_string_lossy();
    let ctx = exec::Context {
        name: &name,
        icon: icon.as_deref(),
        file: &file,
    };
    let command = exec::parse(&e.string("Exec")?, &ctx).ok()?;

    let mut keywords = e.localized_list("Keywords", locale);
    for k in e.list("Keywords") {
        if !keywords.contains(&k) {
            keywords.push(k);
        }
    }

    Some(App {
        name_untranslated: e.string("Name").unwrap_or_else(|| name.clone()),
        name,
        generic_name: e.localized("GenericName", locale),
        comment: e.localized("Comment", locale),
        keywords,
        categories: e.list("Categories"),
        icon,
        command,
        working_dir: e
            .string("Path")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from),
        terminal: e.boolean("Terminal"),
        startup_wm_class: e.string("StartupWMClass"),
        no_display: e.boolean("NoDisplay"),
        prefers_dgpu: e.boolean("PrefersNonDefaultGPU") || e.boolean("X-KDE-RunOnDiscreteGpu"),
        id,
        path,
    })
}

/// Есть ли такая программа: полный путь проверяем сразу, короткое имя ищем в PATH.
fn find_executable(name: &str, path: &[PathBuf]) -> bool {
    let is_exec = |p: &Path| {
        std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    };
    if name.contains('/') {
        return is_exec(Path::new(name));
    }
    path.iter().any(|dir| is_exec(&dir.join(name)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_util::TempDir;

    fn app(name: &str, extra: &str) -> String {
        format!("[Desktop Entry]\nType=Application\nName={name}\nExec={name} %U\n{extra}\n")
    }

    fn settings(dirs: &[&TempDir]) -> Settings {
        Settings {
            dirs: dirs.iter().map(|d| d.0.clone()).collect(),
            locale: Locale::parse("ru_RU.UTF-8"),
            desktops: vec!["XFCE".into()],
            path: vec!["/usr/bin".into(), "/bin".into()],
            hide: vec![],
            rename: vec![],
        }
    }

    fn names(apps: &[App]) -> Vec<&str> {
        apps.iter().map(|a| a.name.as_str()).collect()
    }

    #[test]
    fn cyclic_links_are_skipped_but_external_directories_work() {
        let user = TempDir::new("cyclic-apps");
        let other = TempDir::new("linked-apps");
        user.write("app.desktop", &app("First", ""));
        other.write("extra.desktop", &app("Other", ""));
        std::os::unix::fs::symlink(".", user.0.join("same")).unwrap();
        std::os::unix::fs::symlink(&other.0, user.0.join("more")).unwrap();
        std::os::unix::fs::symlink(&user.0, other.0.join("back")).unwrap();
        let apps = load(&settings(&[&user]));
        assert_eq!(names(&apps), ["First", "Other"]);
        assert_eq!(apps[1].id, "more-extra.desktop");
        let mut dirs = 0;
        walk(&user.0, |_, dir| dirs += usize::from(dir));
        assert_eq!(dirs, 2);
    }

    #[test]
    fn user_overrides_system() {
        let user = TempDir::new("user");
        let system = TempDir::new("system");
        system.write("editor.desktop", &app("Editor", ""));
        system.write("plank.desktop", &app("Plank", ""));
        system.write("files.desktop", &app("Files", ""));
        // Пользователь переименовал редактор и спрятал Plank — как делает macos-look.
        user.write("editor.desktop", &app("Мой редактор", ""));
        user.write("plank.desktop", &app("Plank", "NoDisplay=true"));

        let apps = load(&settings(&[&user, &system]));
        assert_eq!(names(&apps), ["Files", "Мой редактор"]);
        // Для дока скрытый Plank есть, но с пометкой.
        let all = load_all(&settings(&[&user, &system]));
        assert_eq!(names(&all), ["Files", "Plank", "Мой редактор"]);
        assert!(all[1].no_display);
        assert_eq!(apps[1].path, user.0.join("editor.desktop"));
        assert_eq!(apps[0].command, ["Files"]);
    }

    #[test]
    fn prefers_discrete_gpu() {
        let dir = TempDir::new("dgpu");
        dir.write("steam.desktop", &app("Steam", "PrefersNonDefaultGPU=true"));
        dir.write(
            "kgame.desktop",
            &app("KGame", "X-KDE-RunOnDiscreteGpu=true"),
        );
        dir.write("files.desktop", &app("Files", ""));
        let apps = load(&settings(&[&dir]));
        let dgpu = |n: &str| apps.iter().find(|a| a.name == n).unwrap().prefers_dgpu;
        assert!(dgpu("Steam") && dgpu("KGame") && !dgpu("Files"));
    }

    #[test]
    fn subfolder_id() {
        let dir = TempDir::new("sub");
        dir.write("kde/konsole.desktop", &app("Konsole", ""));
        let apps = load(&settings(&[&dir]));
        assert_eq!(apps[0].id, "kde-konsole.desktop");
    }

    #[test]
    fn hide_and_rename_from_settings() {
        let dir = TempDir::new("hide-rename");
        dir.write("files.desktop", &app("Files", ""));
        dir.write("xterm.desktop", &app("XTerm", ""));
        dir.write("kde/konsole.desktop", &app("Konsole", ""));
        let mut s = settings(&[&dir]);
        s.hide = vec!["xterm".into()];
        s.rename = vec![
            ("files".into(), "Проводник".into()),
            ("kde-konsole".into(), "Консоль".into()),
        ];

        // Скрытое не видно в «Программах» и «Поиске», переименованное — под новым
        // именем и на своём месте по алфавиту.
        let apps = load(&s);
        assert_eq!(names(&apps), ["Консоль", "Проводник"]);
        // Доку скрытое остаётся (окна программы нужно узнавать).
        let all = load_all(&s);
        assert_eq!(names(&all), ["XTerm", "Консоль", "Проводник"]);
        assert!(all[0].no_display);
        // Поиск по прежнему названию остаётся (name_untranslated не меняется).
        assert_eq!(apps[1].name_untranslated, "Files");
        // Без настроек — как в ярлыках.
        assert_eq!(
            names(&load(&settings(&[&dir]))),
            ["Files", "Konsole", "XTerm"]
        );
    }

    #[test]
    fn filters() {
        let dir = TempDir::new("filters");
        dir.write("a.desktop", &app("Visible", ""));
        dir.write("b.desktop", &app("Hidden", "Hidden=true"));
        dir.write("c.desktop", &app("Gnome only", "OnlyShowIn=GNOME;KDE;"));
        dir.write("d.desktop", &app("Xfce only", "OnlyShowIn=XFCE;"));
        dir.write("e.desktop", &app("Not xfce", "NotShowIn=XFCE;"));
        dir.write("f.desktop", &app("Missing", "TryExec=no-such-program-xyz"));
        dir.write("g.desktop", &app("Present", "TryExec=sh"));
        dir.write(
            "h.desktop",
            "[Desktop Entry]\nType=Link\nName=Link\nURL=x\n",
        );
        dir.write(
            "i.desktop",
            "[Desktop Entry]\nType=Application\nName=No exec\n",
        );
        dir.write("readme.txt", "not a desktop file");

        let apps = load(&settings(&[&dir]));
        assert_eq!(names(&apps), ["Present", "Visible", "Xfce only"]);
    }

    #[test]
    fn translated_fields() {
        let dir = TempDir::new("ru");
        dir.write(
            "t.desktop",
            "[Desktop Entry]\nType=Application\nName=Terminal\nName[ru]=Терминал\n\
             Exec=xterm\nKeywords=shell;prompt;\nKeywords[ru]=оболочка;shell;\nIcon=utilities-terminal\n",
        );
        let a = &load(&settings(&[&dir]))[0];
        assert_eq!(a.name, "Терминал");
        assert_eq!(a.name_untranslated, "Terminal");
        assert_eq!(a.keywords, ["оболочка", "shell", "prompt"]);
        assert_eq!(a.icon.as_deref(), Some("utilities-terminal"));
    }
}
