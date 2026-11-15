//! Проверка, что всё на месте (`mimshel doctor`): пакеты, тема, панель или своя
//! строка меню, уведомления, раскладки, меню яблока, блокировка, док, сама
//! служба Mimshel. У каждой проверки есть часть, и [`fix_parts`] говорит, что
//! применить, чтобы починить.

use std::path::Path;

use mimshel_core::config::Config;

use crate::paths::{
    APPLE_MENU, APPS_SHORTCUT, Paths, SHORTCUTS, exec_word, shell_word, shortcut_command,
};
use crate::sys::{DESKTOP_OFF, OLD_PANEL_OFF, PANEL_OFF, THUNAR_DAEMON, THUNAR_OFF};
use crate::sys::{
    bus_owner, home, in_desktop_session, keyboard_ok, output, output_any, parent, pgrep, read,
    running, succeeds, xget, xget_list,
};

/// Пакеты, которые ставит наш установщик (`install.sh`).
const PACKAGES: &[&str] = &[
    "inter-font",
    "zenity",
    "xss-lock",
    "xorg-xset",
    "xorg-xrandr",
    "xorg-xkbcomp",
    "xorg-xinput",
    "appmenu-gtk-module",
    "sassc",
    "network-manager-applet",
    "xfce4-taskmanager",
];
/// Глобальное меню в панели Xfce (если строка меню — панель Xfce).
const APPMENU_PACKAGES: &[&str] = &["vala-panel-appmenu-xfce", "vala-panel-appmenu-registrar"];
/// Модули верхней панели Xfce по порядку (когда строка меню — панель Xfce).
const PANEL_PLUGINS: &[&str] = &[
    "applicationsmenu",
    "appmenu",
    "separator",
    "systray",
    "xkb",
    "pulseaudio",
    "power-manager-plugin",
    "notification-plugin",
    "separator",
    "clock",
];
const SESSION: &str = "/sessions/Failsafe";
/// Наблюдатели службы (см. `apps/mimshel/src/status.rs`).
const WATCHERS: &str = r"^(pactl subscribe|udevadm monitor --kernel --subsystem-match=power_supply|xfconf-query -c xfce4-notifyd -m)";

pub struct Check {
    /// Часть оформления: env, install, look, wallpaper, panel, notify, menu,
    /// lock, power, dock, mimshel; config — свой файл настроек, его правят руками;
    /// build — the installed program itself, mended by installing another.
    pub part: &'static str,
    pub what: String,
    pub ok: bool,
    /// Как починить (может быть пустой).
    pub hint: String,
}

/// Все проверки. `cfg` — настройки Mimshel, `config` — их файл.
pub fn checks(cfg: &Config, config: Option<&Path>) -> Vec<Check> {
    let mut out = Vec::new();
    let mut add = |part: &'static str, what: &str, ok: bool, hint: &str| {
        out.push(Check {
            part,
            what: what.to_string(),
            ok,
            hint: hint.to_string(),
        });
    };
    let paths = Paths::new();

    add(
        "env",
        "графический сеанс доступен",
        xget("xsettings", "/Net/ThemeName").is_some(),
        "войдите в систему в окне ВМ",
    );

    // Пакеты: свои и прежних программ, которым отданы части.
    let hint = "./install.sh в папке проекта";
    let mut extra: Vec<&str> = Vec::new();
    if !cfg.dock {
        extra.push("plank");
    }
    if !cfg.search_panel || !cfg.apps_panel {
        extra.push("rofi");
    }
    if !cfg.menubar {
        extra.extend(APPMENU_PACKAGES);
    }
    // Одним вызовом pacman — установленные он печатает.
    let all: Vec<&str> = PACKAGES.iter().chain(&extra).copied().collect();
    let mut q = vec!["pacman", "-Q"];
    q.extend(&all);
    let installed = output_any(&q);
    let have = |p: &str| {
        installed
            .lines()
            .any(|l| l.split_whitespace().next() == Some(p))
    };
    for p in &all {
        add("install", &format!("пакет {p}"), have(p), hint);
    }
    // Wherever GTK finds a theme, not only in the home folder: a theme
    // from /usr/share chosen in the settings window is installed all right,
    // and looking only at ~/.themes reported it as a fault nothing could fix.
    let theme_dir = crate::themes::gtk_theme_dir(&cfg.gtk_theme);
    add(
        "install",
        &format!("тема {}", cfg.gtk_theme),
        theme_dir.is_some(),
        "поставьте тему в ~/.themes или выберите другую в настройках",
    );
    // Not every GTK theme draws window frames: xfwm4 then keeps its own.
    if let Some(dir) = theme_dir.filter(|d| d.starts_with(crate::sys::home())) {
        add(
            "install",
            &format!("оформление окон {}", cfg.gtk_theme),
            dir.join("xfwm4").is_dir(),
            "в теме нет оформления окон (папка xfwm4)",
        );
    }
    add(
        "install",
        &format!("курсор {}", cfg.cursor_theme),
        crate::themes::cursor_themes().contains(&cfg.cursor_theme),
        "поставьте курсор в ~/.local/share/icons или выберите другой в настройках",
    );
    let (sw, sh) = crate::lock::screen_size();
    let wallpaper = mimshel_wallpaper::Style::parse(&cfg.wallpaper).map_or_else(
        || std::path::PathBuf::from(&cfg.wallpaper),
        |st| crate::parts::wallpaper_path(st, sw as u32, sh as u32),
    );
    // Own wallpapers: drawn, and by this program's revision of the drawing
    // (a picture that merely exists may be an older build's).
    let own_wallpaper = mimshel_wallpaper::Style::parse(&cfg.wallpaper).is_some();
    add(
        "wallpaper",
        &format!("обои {}", cfg.wallpaper),
        if own_wallpaper {
            crate::parts::wallpaper_drawn(&wallpaper)
        } else {
            wallpaper.exists()
        },
        "mimshel apply wallpaper",
    );
    add(
        "install",
        "шрифт Inter",
        output_any(&["fc-list", ":family"]).contains("Inter"),
        hint,
    );

    // Оформление.
    let xs = |p: &str| xget("xsettings", p);
    add(
        "look",
        &format!("тема программ: {}", cfg.gtk_theme),
        xs("/Net/ThemeName").as_deref() == Some(&cfg.gtk_theme),
        "mimshel apply look",
    );
    // С готовыми PNG программам GTK ставится тема «…-png» (см. png_icons).
    let icon_theme = if cfg.icon_theme == crate::parts::OVERLAY_THEME && cfg.png_icons {
        crate::png_icons::theme_name(&cfg.icon_theme)
    } else {
        cfg.icon_theme.clone()
    };
    add(
        "look",
        &format!("значки: {icon_theme}"),
        xs("/Net/IconThemeName").as_deref() == Some(&icon_theme),
        "mimshel apply icons",
    );
    if cfg.icon_theme == crate::parts::OVERLAY_THEME {
        add(
            "look",
            "надстройка значков: знак вместо яблока Apple",
            crate::parts::overlay_logo_current(&paths),
            "mimshel apply icons",
        );
    }
    add(
        "look",
        &format!("курсор: {}", cfg.cursor_theme),
        xs("/Gtk/CursorThemeName").as_deref() == Some(&cfg.cursor_theme),
        "mimshel apply look",
    );
    add(
        "look",
        "шрифт",
        xs("/Gtk/FontName").as_deref() == Some(&*format!("{} 10", cfg.font)),
        "mimshel apply look",
    );
    add(
        "look",
        &format!("тема окон: {}", cfg.gtk_theme),
        xget("xfwm4", "/general/theme").as_deref() == Some(&cfg.gtk_theme),
        "mimshel apply look",
    );
    add(
        "look",
        "композитинг (тени, прозрачность)",
        xget("xfwm4", "/general/use_compositing").as_deref() == Some("true"),
        "",
    );
    let session = crate::sys::session_env();
    add(
        "look",
        "меню GTK-программ уходит в строку меню (GTK_MODULES в сеансе)",
        session
            .get("GTK_MODULES")
            .is_some_and(|m| m.contains("appmenu-gtk-module")),
        "выйдите из системы и войдите снова (модуль подключается при входе)",
    );
    add(
        "look",
        "модуль меню не включён «на лету» (роняет программы)",
        xs("/Gtk/Modules").is_none(),
        "mimshel apply look",
    );
    add(
        "look",
        "правки для программ GTK записаны (рамка выделения в Проводнике)",
        crate::gtk_fixes::current(),
        "mimshel apply look",
    );
    let gtk4 = home().join(".config/gtk-4.0/gtk.css");
    add(
        "look",
        "тема для GTK4-программ",
        gtk4.is_symlink()
            && gtk4.exists()
            && std::fs::read_link(&gtk4)
                .is_ok_and(|t| t.to_string_lossy().contains(&cfg.gtk_theme)),
        "mimshel apply look",
    );

    // Обои на каждом мониторе, где они заданы.
    let image = wallpaper.to_string_lossy();
    let last_image = |m: &str| {
        xget(
            "xfce4-desktop",
            &format!("/backdrop/screen0/{m}/workspace0/last-image"),
        )
    };
    let mons: Vec<String> = crate::sys::monitors()
        .into_iter()
        .filter(|m| last_image(m).is_some())
        .collect();
    add(
        "wallpaper",
        &format!("обои на всех мониторах: {}", cfg.wallpaper),
        !mons.is_empty()
            && mons
                .iter()
                .all(|m| last_image(m).as_deref() == Some(&*image)),
        "",
    );

    // Экран входа (LightDM): информационно, не ошибка ни в одном случае.
    let greeter_styled = crate::greeter::is_ours(&read(Path::new(crate::greeter::CONF)));
    add(
        "greeter",
        if greeter_styled {
            "экран входа в систему — оформление Mimshel"
        } else {
            "экран входа в систему — стандартный (mimshel apply greeter — оформить)"
        },
        true,
        "",
    );

    // Crashes in the last week — information, not a failure: like the
    // greeter line, `ok` is always true so `doctor --fix` never tries to
    // "fix" it.
    let (crashes, newest) = crash_week();
    if crashes == 0 {
        add("mimshel", "сбоев за неделю не было", true, "");
    } else {
        add(
            "mimshel",
            &format!("сбоев за неделю: {crashes} (последний: {newest})"),
            true,
            "подробности: mimshel crashes",
        );
    }

    // Строка меню: своя или панель Xfce.
    if cfg.menubar {
        add(
            "panel",
            "строка меню — Mimshel: панель Xfce не запускается при входе",
            (panel_session_slot(PANEL_OFF) || OLD_PANEL_OFF.iter().any(|c| panel_session_slot(c)))
                && !panel_session_slot(&["xfce4-panel"]),
            "mimshel apply menubar",
        );
        add(
            "panel",
            "панель Xfce остановлена",
            !running("xfce4-panel"),
            "mimshel apply menubar",
        );
    } else {
        let ids = xget_list("xfce4-panel", "/panels/panel-1/plugin-ids");
        let have: Vec<String> = ids
            .iter()
            .filter_map(|i| xget("xfce4-panel", &format!("/plugins/plugin-{i}")))
            .collect();
        add(
            "panel",
            "одна верхняя панель",
            xget_list("xfce4-panel", "/panels") == ["1"],
            "",
        );
        add(
            "panel",
            "состав верхней панели",
            have == PANEL_PLUGINS,
            &format!("ожидалось {PANEL_PLUGINS:?}, сейчас {have:?}"),
        );
        add("panel", "панель запущена", running("xfce4-panel"), "");
        add(
            "panel",
            "панель Xfce запускается при входе",
            !(panel_session_slot(PANEL_OFF) || OLD_PANEL_OFF.iter().any(|c| panel_session_slot(c))),
            "mimshel apply menubar",
        );
    }

    if cfg.menu_icon == crate::parts::LOGO_NAME {
        add(
            "panel",
            "знак меню (планета) на месте",
            crate::parts::logo_current(),
            "mimshel apply menubar",
        );
    }
    let masked = output_any(&["systemctl", "--user", "is-enabled", "xfce4-notifyd.service"]).trim()
        == "masked";
    if cfg.notify {
        add(
            "notify",
            "уведомления показывает Mimshel",
            ours(&bus_owner("org.freedesktop.Notifications")),
            "mimshel apply notify",
        );
        add(
            "notify",
            "xfce4-notifyd не запускается (служба замаскирована)",
            masked,
            "mimshel apply notify",
        );
    } else {
        add(
            "notify",
            "xfce4-notifyd не замаскирован",
            !masked,
            "mimshel apply notify",
        );
    }
    if cfg.desktop {
        add(
            "desktop",
            "рабочий стол рисует Mimshel: xfdesktop не запущен",
            !running("xfdesktop"),
            "mimshel apply desktop",
        );
        add(
            "desktop",
            "xfdesktop не запускается при входе",
            panel_session_slot(DESKTOP_OFF) && !panel_session_slot(&["xfdesktop"]),
            "mimshel apply desktop",
        );
    } else {
        add(
            "desktop",
            "рабочий стол — xfdesktop запущен",
            running("xfdesktop"),
            "mimshel apply desktop",
        );
    }
    if cfg.folders {
        add(
            "folders",
            "Проводник свой: Thunar не держится в памяти с входа",
            panel_session_slot(THUNAR_OFF) && !panel_session_slot(THUNAR_DAEMON),
            "mimshel apply folders",
        );
    }
    add(
        "panel",
        "все раскладки клавиатуры загружены",
        keyboard_ok(),
        "setxkbmap — см. урок 9 в CLAUDE.md проекта",
    );
    if Path::new("/etc/xdg/autostart/nm-applet.desktop").exists() {
        add(
            "panel",
            "nm-applet — значок современным способом (--indicator)",
            read(&paths.autostart.join("nm-applet.desktop")).contains("--indicator"),
            "mimshel apply menubar",
        );
    }

    // Меню яблока, окна «Программы» и «Поиск».
    let menu_dir = paths.main_menu_items();
    add(
        "menu",
        "файл главного меню",
        read(&paths.main_menu()) == crate::parts::main_menu_text(&paths),
        "mimshel apply launchers",
    );
    for (id, label, _) in APPLE_MENU {
        add(
            "menu",
            &format!("пункт «{label}» → mimshel action {id}"),
            read(&menu_dir.join(format!("{}-{id}.desktop", mimshel_core::names::APP))).contains(
                &format!("Exec={} action {id}\n", exec_word(&paths.shell_bin)),
            ),
            "mimshel apply launchers",
        );
    }
    add(
        "menu",
        "ярлык системных настроек",
        read(&paths.applications.join("mimshel-settings.desktop"))
            .contains(&format!("Exec={} settings\n", exec_word(&paths.shell_bin))),
        "mimshel apply launchers",
    );
    let apps_desktop = paths
        .applications
        .join(format!("{}.desktop", crate::parts::APPS_DESKTOP));
    add(
        "menu",
        "значок «Программы» в доке",
        apps_desktop.exists(),
        "",
    );
    for s in SHORTCUTS {
        let want = shortcut_command(&paths, s, cfg.part(s.part) == Some(true));
        add(
            "menu",
            &format!("сочетание {} → {want}", s.keys),
            xget(
                "xfce4-keyboard-shortcuts",
                &format!("/commands/custom/{}", s.keys),
            )
            .as_deref()
                == Some(&*want),
            "",
        );
    }
    let apps_cmd = shortcut_command(&paths, &APPS_SHORTCUT, cfg.apps_panel);
    add(
        "menu",
        &format!(
            "значок «Программы» → {}",
            if cfg.apps_panel {
                mimshel_core::names::APP
            } else {
                "rofi"
            }
        ),
        read(&apps_desktop).contains(&format!("Exec={apps_cmd}\n")),
        "",
    );

    // Блокировка экрана и питание.
    add(
        "lock",
        "команда блокировки → mimshel lock",
        xget("xfce4-session", "/general/LockCommand").as_deref()
            == Some(&*format!("{} lock", shell_word(&paths.shell_bin))),
        "mimshel apply lock",
    );
    add(
        "lock",
        &format!(
            "сочетание {} → {}",
            crate::lock::LOCK_SHORTCUT,
            crate::lock::LOCK_SHORTCUT_COMMAND
        ),
        xget(
            "xfce4-keyboard-shortcuts",
            &format!("/commands/custom/{}", crate::lock::LOCK_SHORTCUT),
        )
        .as_deref()
            == Some(crate::lock::LOCK_SHORTCUT_COMMAND),
        "mimshel apply lock",
    );
    add(
        "lock",
        "служба PAM для проверки пароля на экране блокировки",
        crate::lock::pam_service().is_some(),
        "нет /etc/pam.d/login — поставьте пакет входа в систему (util-linux, login)",
    );
    let xss = pgrep("^xss-lock(\\s|$)");
    add(
        "lock",
        "xss-lock запущен (блокировка при бездействии и перед сном)",
        !xss.is_empty(),
        "",
    );
    add(
        "lock",
        "xss-lock в сеансе рабочего стола",
        xss.first().is_some_and(|&p| in_desktop_session(p)),
        "выйдите из системы и войдите снова (или перезагрузите ВМ)",
    );
    // Запущенный xss-lock не перезапускают (урок 3) — новая команда
    // заработает со следующего входа.
    add(
        "lock",
        "xss-lock вызывает mimshel lock",
        xss.first().is_some_and(|p| {
            std::fs::read(format!("/proc/{p}/cmdline")).is_ok_and(|c| {
                let c = String::from_utf8_lossy(&c);
                c.contains("mimshel\0lock") || c.contains("shell\0lock")
            })
        }),
        "выйдите из системы и войдите снова",
    );
    add(
        "lock",
        "автозапуск xss-lock → mimshel lock",
        read(&paths.autostart.join(crate::parts::LOCK_AUTOSTART))
            .contains(&format!("-- {} lock --nofork", exec_word(&paths.shell_bin))),
        "mimshel apply lock",
    );
    add(
        "lock",
        "старая заставка Xfce отключена",
        read(&paths.autostart.join("xfce4-screensaver.desktop"))
            == crate::parts::screensaver_off_text()
            && !running("xfce4-screensaver"),
        "mimshel apply lock",
    );
    add(
        "lock",
        "заставку Xfce не запустит D-Bus (иначе блокирует она, своим окном)",
        read(&crate::lock::screensaver_service()).contains("Exec=/bin/false"),
        "mimshel apply lock",
    );
    let (w, h) = crate::lock::screen_size();
    add(
        "lock",
        &format!("фон блокировки {w}x{h}"),
        mimshel_core::names::dir_in(&home().join(".cache"))
            .join(format!("lock/bg-{w}x{h}.png"))
            .exists(),
        "mimshel apply lock",
    );
    if succeeds(&["systemd-detect-virt", "-q"]) {
        for key in ["inactivity-on-ac", "inactivity-on-battery"] {
            // «Никогда» — 0 (xfce4-power-manager 4.20); 14 — уже через 14 минут.
            add(
                "power",
                &format!("ВМ: нет автосна ({key})"),
                xget(
                    "xfce4-power-manager",
                    &format!("/xfce4-power-manager/{key}"),
                )
                .as_deref()
                    == Some(crate::parts::SLEEP_NEVER),
                "mimshel apply power",
            );
        }
    }

    // Служба Mimshel.
    if cfg.shell_needed() {
        add(
            "mimshel",
            "программа mimshel установлена",
            paths.shell_bin.exists(),
            "в папке проекта: cargo build --release && install -m 755 target/release/mimshel ~/.local/bin/",
        );
        add(
            "mimshel",
            "автозапуск службы Mimshel",
            read(&paths.autostart.join(crate::parts::DAEMON_AUTOSTART))
                == crate::parts::daemon_autostart_text(&paths),
            "mimshel apply service",
        );
        // The guard starts the kept build when the installed one falls at
        // its start (see `kept`). Nothing `apply` can mend: a fixed build is.
        add(
            "build",
            "служба работает на установленной сборке (не на прежней запасной)",
            !crate::kept::Kept::new().is_some_and(|k| k.is_bad(&paths.shell_bin)),
            "установленная сборка падала при запуске (mimshel crashes) — поставьте исправленную",
        );
        let guard = [
            pgrep(r"^(\S*/)?mimshel daemon$"),
            pgrep(r"^(\S*/)?shell daemon$"),
        ]
        .concat();
        add("mimshel", "служба Mimshel запущена", !guard.is_empty(), "");
        add(
            "mimshel",
            "служба Mimshel в сеансе рабочего стола (не по SSH)",
            guard.first().is_some_and(|&p| in_desktop_session(p)),
            "mimshel apply service из терминала рабочего стола или перезайдите в сеанс",
        );
        if let Some(path) = config {
            let error = match std::fs::read_to_string(path) {
                Ok(text) => mimshel_core::config::toml_error(&text),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                Err(e) => Some(e.to_string()),
            };
            let hint = error.unwrap_or_default();
            add(
                "config",
                &format!("файл настроек {} без ошибок", path.display()),
                hint.is_empty(),
                &hint,
            );
        }
        if cfg.menubar {
            for (name, what) in [
                ("org.kde.StatusNotifierWatcher", "значки трея"),
                ("com.canonical.AppMenu.Registrar", "глобальное меню"),
            ] {
                add(
                    "mimshel",
                    &format!("{what} принимает Mimshel"),
                    ours(&bus_owner(name)),
                    "mimshel apply service",
                );
            }
        }
        // Наблюдатели (звук, батарея, «Не беспокоить») — только у живой службы.
        let child = [
            pgrep(r"^(\S*/)?mimshel daemon --child$"),
            pgrep(r"^(\S*/)?shell daemon --child$"),
        ]
        .concat();
        let orphans = pgrep(WATCHERS)
            .into_iter()
            .filter(|&w| parent(w).is_none_or(|p| !child.contains(&p)))
            .count();
        add(
            "mimshel",
            "нет брошенных наблюдателей (pactl, udevadm, xfconf-query)",
            orphans == 0,
            &format!("лишних процессов: {orphans}"),
        );
    }

    // Док.
    if cfg.dock {
        add(
            "dock",
            "док — Mimshel, Plank не запущен",
            !running("plank"),
            "mimshel apply dock",
        );
        add(
            "dock",
            "автозапуск Plank выключен",
            !paths.autostart.join("plank.desktop").exists(),
            "mimshel apply dock",
        );
    } else {
        add("dock", "Plank запущен", running("plank"), "");
        add(
            "dock",
            "автозапуск дока",
            paths.autostart.join("plank.desktop").exists(),
            "",
        );
        let theme = output(&["dconf", "read", "/net/launchpad/plank/docks/dock1/theme"])
            .unwrap_or_default();
        // Та же тема, что ставит `mimshel apply dock`.
        let want = if home()
            .join(".local/share/plank/themes")
            .join(&cfg.gtk_theme)
            .is_dir()
        {
            cfg.gtk_theme.as_str()
        } else {
            "Transparent"
        };
        add(
            "dock",
            "тема дока",
            theme.trim().trim_matches('\'') == want,
            "mimshel apply dock",
        );
        let items: Vec<_> = std::fs::read_dir(home().join(".config/plank/dock1/launchers"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "dockitem"))
            .collect();
        add("dock", "значки дока", !items.is_empty(), "");
        for item in items {
            let text = read(&item);
            let target = text.rsplit_once("file://").map_or("", |t| t.1.trim());
            add(
                "dock",
                &format!(
                    "значок {} ведёт на программу",
                    item.file_stem().unwrap_or_default().to_string_lossy()
                ),
                Path::new(target).exists(),
                "удалите программу из dock.apps или установите её",
            );
        }
    }
    out
}

/// Что применить, чтобы починить найденное: части [`crate::parts`]
/// (`install` — не хватает пакетов: их ставит установщик).
/// `None` — чинить нечего или нельзя (нет сеанса).
pub fn fix_parts(checks: &[Check]) -> Option<Vec<&'static str>> {
    let mut parts: Vec<&'static str> = Vec::new();
    for c in checks.iter().filter(|c| !c.ok) {
        match c.part {
            "env" => return None,
            // Ошибку в файле настроек исправит только человек; a build that
            // falls is mended by installing another.
            "config" | "build" => continue,
            _ => {}
        }
        let part = match c.part {
            "panel" => "menubar",
            "mimshel" => "service",
            p => p,
        };
        if !parts.contains(&part) {
            parts.push(part);
        }
    }
    (!parts.is_empty()).then_some(parts)
}

/// The parts `mimshel apply` takes that mend `parts` (as [`fix_parts`] names
/// them). Packages and themes (`install`) are the installer's work, not ours.
pub fn apply_names(parts: &[&'static str]) -> Vec<&'static str> {
    parts
        .iter()
        .filter_map(|part| match *part {
            "install" => None,
            "menu" => Some("launchers"),
            part => crate::parts::APPLY_PARTS
                .iter()
                .copied()
                .find(|name| *name == part),
        })
        .collect()
}

/// How many checks failed in each part, in the order the parts come up.
pub fn failed_by_part(checks: &[Check]) -> Vec<(&'static str, usize)> {
    let mut parts: Vec<(&'static str, usize)> = Vec::new();
    for check in checks.iter().filter(|c| !c.ok) {
        match parts.iter_mut().find(|(part, _)| *part == check.part) {
            Some((_, count)) => *count += 1,
            None => parts.push((check.part, 1)),
        }
    }
    parts
}

/// The checks as JSON for other programs (`mimshel doctor --json`): an array
/// of `{"part", "what", "ok", "hint"}`, one object per line.
pub fn json(checks: &[Check]) -> String {
    let lines: Vec<String> = checks
        .iter()
        .map(|c| {
            format!(
                "  {{\"part\": {}, \"what\": {}, \"ok\": {}, \"hint\": {}}}",
                json_string(c.part),
                json_string(&c.what),
                c.ok,
                json_string(&c.hint)
            )
        })
        .collect();
    if lines.is_empty() {
        return "[]\n".to_string();
    }
    format!("[\n{}\n]\n", lines.join(",\n"))
}

fn json_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Наша ли программа держит имя на шине (новое имя процесса или прежнее).
fn ours(comm: &str) -> bool {
    comm == mimshel_core::names::APP || comm == mimshel_core::names::OLD
}

/// Есть ли в списке запуска сеанса строка с такой командой.
fn panel_session_slot(command: &[&str]) -> bool {
    let count: usize = xget("xfce4-session", &format!("{SESSION}/Count"))
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    (0..count)
        .any(|i| xget_list("xfce4-session", &format!("{SESSION}/Client{i}_Command")) == command)
}

/// How many crash reports in `crashes` are from the last 7 days, and the
/// reason of the newest one (in Russian, as `mimshel crashes` lists it).
fn crash_week() -> (usize, String) {
    let Some(dir) = mimshel_core::crash::state_dir().map(|d| d.join("crashes")) else {
        return (0, String::new());
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return (0, String::new());
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let week_ago = now.saturating_sub(mimshel_core::crash::WEEK_SECS);
    let mut fresh: Vec<String> = entries
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".txt") && mimshel_core::crash::stamp_seconds(n).is_some())
        .filter(|n| mimshel_core::crash::stamp_seconds(n).is_some_and(|t| t >= week_ago))
        .collect();
    fresh.sort();
    let count = fresh.len();
    let newest = fresh
        .last()
        .and_then(|n| std::fs::read_to_string(dir.join(n)).ok())
        .and_then(|t| mimshel_core::crash::report_summary(&t))
        .unwrap_or_default();
    (count, newest)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(part: &'static str, ok: bool) -> Check {
        Check {
            part,
            what: String::new(),
            ok,
            hint: String::new(),
        }
    }

    #[test]
    fn parts_to_fix() {
        assert_eq!(fix_parts(&[check("look", true)]), None);
        assert_eq!(
            fix_parts(&[
                check("mimshel", false),
                check("dock", false),
                check("menu", false),
                check("look", true),
                check("config", false),
            ]),
            Some(vec!["service", "dock", "menu"])
        );
        assert_eq!(fix_parts(&[check("config", false)]), None);
        assert_eq!(fix_parts(&[check("build", false)]), None);
    }

    #[test]
    fn names_for_apply() {
        // `panel` and `mimshel` are already `menubar` and `service` here.
        assert_eq!(
            apply_names(&["install", "menu", "menubar", "service", "wallpaper"]),
            ["launchers", "menubar", "service", "wallpaper"]
        );
        assert!(apply_names(&["install"]).is_empty());
    }

    #[test]
    fn failures_counted_by_part() {
        assert!(failed_by_part(&[check("look", true)]).is_empty());
        assert_eq!(
            failed_by_part(&[
                check("lock", false),
                check("look", true),
                check("dock", false),
                check("lock", false),
            ]),
            [("lock", 2), ("dock", 1)]
        );
    }

    #[test]
    fn json_escapes_what_it_must() {
        assert_eq!(json(&[]), "[]\n");
        let checks = [
            Check {
                part: "look",
                what: "тема \"Colloid\"".into(),
                ok: true,
                hint: String::new(),
            },
            Check {
                part: "config",
                what: "a\\b".into(),
                ok: false,
                hint: "line 1\nline 2\u{1}".into(),
            },
        ];
        assert_eq!(
            json(&checks),
            "[\n  {\"part\": \"look\", \"what\": \"тема \\\"Colloid\\\"\", \"ok\": true, \"hint\": \"\"},\n  \
             {\"part\": \"config\", \"what\": \"a\\\\b\", \"ok\": false, \"hint\": \"line 1\\nline 2\\u0001\"}\n]\n"
        );
        assert_eq!(
            fix_parts(&[check("dock", false), check("env", false)]),
            None
        );
    }
}
