//! Проверка, что всё на месте (`mimshel doctor`): пакеты, тема, панель или своя
//! строка меню, уведомления, раскладки, меню яблока, блокировка, док, сама
//! служба Mimshel. У каждой проверки есть часть, и [`fix_parts`] говорит, что
//! применить, чтобы починить.

use std::path::Path;

use mimshel_core::config::Config;
use mimshel_core::i18n::{Language, t};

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
const WATCHERS: &str = r"^(pactl subscribe|udevadm monitor --kernel --subsystem-match=(power_supply|backlight)|xfconf-query -c xfce4-notifyd -m)";

/// A text of a check: a key of the language table and what goes into its
/// `{0}`, `{1}`… places; or words that are the same in every language (a
/// command to run, a message of the settings file's reader).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Text {
    key: &'static str,
    args: Vec<String>,
}

impl Text {
    /// No text.
    pub fn none() -> Text {
        Text::default()
    }

    /// The same words in every language.
    pub fn plain(words: &str) -> Text {
        Text {
            key: "",
            args: vec![words.to_string()],
        }
    }

    /// The key in the language table; empty for [`Text::plain`].
    pub fn key(&self) -> &'static str {
        self.key
    }

    pub fn in_lang(&self, lang: Language) -> String {
        if self.key.is_empty() {
            return self.args.first().cloned().unwrap_or_default();
        }
        let mut words = t(lang, self.key).to_string();
        for (place, arg) in self.args.iter().enumerate() {
            words = words.replace(&format!("{{{place}}}"), arg);
        }
        words
    }
}

fn msg(key: &'static str, args: &[&str]) -> Text {
    Text {
        key,
        args: args.iter().map(|a| a.to_string()).collect(),
    }
}

#[derive(Debug, Default)]
pub struct Check {
    /// Часть оформления: env, install, look, wallpaper, panel, notify, menu,
    /// lock, power, dock, mimshel; config — свой файл настроек, его правят руками;
    /// build — the installed program itself, mended by installing another.
    pub part: &'static str,
    pub what: String,
    pub ok: bool,
    /// Как починить (может быть пустой).
    pub hint: String,
    /// `what` and `hint` for any language (the two above are Russian, for
    /// the terminal).
    pub what_text: Text,
    pub hint_text: Text,
}

// A desktop-type window also used by the shell for video wallpapers. Xfdesktop
// itself uses the Xfce setting that we are checking.
fn backdrop_class(properties: &str) -> Option<&str> {
    let mut desktop = false;
    let mut class = None;
    for line in properties.lines() {
        let Some((property, value)) = line.split_once(" = ") else {
            continue;
        };
        match property {
            "_NET_WM_WINDOW_TYPE(ATOM)" => {
                desktop = value
                    .split(", ")
                    .any(|kind| kind == "_NET_WM_WINDOW_TYPE_DESKTOP");
            }
            "WM_CLASS(STRING)" => class = value.rsplit(", ").next().map(|s| s.trim_matches('"')),
            _ => {}
        }
    }
    class.filter(|name| {
        desktop
            && !name.is_empty()
            && ![
                mimshel_core::names::CLASS,
                mimshel_core::names::OLD_CLASS,
                "xfdesktop",
            ]
            .iter()
            .any(|own| name.eq_ignore_ascii_case(own))
    })
}

fn external_backdrop() -> Option<String> {
    let list = output_any(&[
        "xprop",
        "-root",
        "_NET_CLIENT_LIST_STACKING",
        "_NET_CLIENT_LIST",
    ]);
    let windows = list.lines().find(|line| line.contains("0x"))?;
    windows
        .split([' ', ','])
        .filter(|id| id.starts_with("0x"))
        .find_map(|id| {
            let properties = output_any(&["xprop", "-id", id, "_NET_WM_WINDOW_TYPE", "WM_CLASS"]);
            backdrop_class(&properties).map(str::to_owned)
        })
}

/// Все проверки. `cfg` — настройки Mimshel, `config` — их файл.
pub fn checks(cfg: &Config, config: Option<&Path>) -> Vec<Check> {
    let mut out = Vec::new();
    // The terminal's words stay Russian (CLAUDE.md); the texts themselves
    // go along for whoever shows a check in another language.
    let mut add = |part: &'static str, what: Text, ok: bool, hint: Text| {
        out.push(Check {
            part,
            what: what.in_lang(Language::Ru),
            ok,
            hint: hint.in_lang(Language::Ru),
            what_text: what,
            hint_text: hint,
        });
    };
    let paths = Paths::new();

    add(
        "env",
        msg("doctor.session", &[]),
        xget("xsettings", "/Net/ThemeName").is_some(),
        msg("doctor.h_log_in", &[]),
    );

    // Пакеты: свои и прежних программ, которым отданы части.
    let hint = msg("doctor.h_install", &[]);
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
        add(
            "install",
            msg("doctor.package", &[p]),
            have(p),
            hint.clone(),
        );
    }
    // Wherever GTK finds a theme, not only in the home folder: a theme
    // from /usr/share chosen in the settings window is installed all right,
    // and looking only at ~/.themes reported it as a fault nothing could fix.
    let theme_dir = crate::themes::gtk_theme_dir(&cfg.gtk_theme);
    add(
        "install",
        msg("doctor.theme_installed", &[&cfg.gtk_theme]),
        theme_dir.is_some(),
        msg("doctor.h_theme", &[]),
    );
    // Not every GTK theme draws window frames: xfwm4 then keeps its own.
    if let Some(dir) = theme_dir.filter(|d| d.starts_with(crate::sys::home())) {
        add(
            "install",
            msg("doctor.theme_frames", &[&cfg.gtk_theme]),
            dir.join("xfwm4").is_dir(),
            msg("doctor.h_no_frames", &[]),
        );
    }
    add(
        "install",
        msg("doctor.cursor_installed", &[&cfg.cursor_theme]),
        crate::themes::cursor_themes().contains(&cfg.cursor_theme),
        msg("doctor.h_cursor", &[]),
    );
    let (sw, sh) = crate::lock::screen_size();
    let wallpaper = mimshel_wallpaper::Style::parse(&cfg.wallpaper).map_or_else(
        || std::path::PathBuf::from(&cfg.wallpaper),
        |st| crate::parts::wallpaper_path(st, sw as u32, sh as u32),
    );
    // Own wallpapers: drawn, and by this program's revision of the drawing
    // (a picture that merely exists may be an older build's).
    let provider = external_backdrop();
    let own_wallpaper = mimshel_wallpaper::Style::parse(&cfg.wallpaper).is_some();
    add(
        if provider.is_some() {
            "config"
        } else {
            "wallpaper"
        },
        msg("doctor.wallpaper_drawn", &[&cfg.wallpaper]),
        if own_wallpaper {
            crate::parts::wallpaper_drawn(&wallpaper)
        } else {
            wallpaper.exists()
        },
        if provider.is_some() {
            Text::none()
        } else {
            Text::plain("mimshel apply wallpaper")
        },
    );
    add(
        "install",
        msg("doctor.font_inter", &[]),
        output_any(&["fc-list", ":family"]).contains("Inter"),
        hint.clone(),
    );

    // Оформление.
    let xs = |p: &str| xget("xsettings", p);
    add(
        "look",
        msg("doctor.gtk_theme", &[&cfg.gtk_theme]),
        xs("/Net/ThemeName").as_deref() == Some(&cfg.gtk_theme),
        Text::plain("mimshel apply look"),
    );
    // С готовыми PNG программам GTK ставится тема «…-png» (см. png_icons).
    let icon_theme = if cfg.icon_theme == crate::parts::OVERLAY_THEME && cfg.png_icons {
        crate::png_icons::theme_name(&cfg.icon_theme)
    } else {
        cfg.icon_theme.clone()
    };
    add(
        "look",
        msg("doctor.icons", &[&icon_theme]),
        xs("/Net/IconThemeName").as_deref() == Some(&icon_theme),
        Text::plain("mimshel apply icons"),
    );
    if cfg.icon_theme == crate::parts::OVERLAY_THEME {
        add(
            "look",
            msg("doctor.overlay_logo", &[]),
            crate::parts::overlay_logo_current(&paths),
            Text::plain("mimshel apply icons"),
        );
    }
    add(
        "look",
        msg("doctor.cursor", &[&cfg.cursor_theme]),
        xs("/Gtk/CursorThemeName").as_deref() == Some(&cfg.cursor_theme),
        Text::plain("mimshel apply look"),
    );
    add(
        "look",
        msg("doctor.font", &[]),
        xs("/Gtk/FontName").as_deref() == Some(&*format!("{} 10", cfg.font)),
        Text::plain("mimshel apply look"),
    );
    add(
        "look",
        msg("doctor.window_theme", &[&cfg.gtk_theme]),
        xget("xfwm4", "/general/theme").as_deref() == Some(&cfg.gtk_theme),
        Text::plain("mimshel apply look"),
    );
    let active = mimshel_x11::compositing_active();
    add(
        "look",
        msg("doctor.compositing", &[]),
        active == Some(true),
        match active {
            Some(true) => Text::none(),
            Some(false) => msg("doctor.h_compositor", &[]),
            None => msg("doctor.h_no_x11", &[]),
        },
    );
    let saved = xget("xfwm4", "/general/use_compositing");
    add(
        "look",
        msg("doctor.compositing_saved", &[]),
        saved.as_deref() == Some("true"),
        Text::plain("mimshel apply look"),
    );
    let session = crate::sys::session_env();
    add(
        "look",
        msg("doctor.gtk_modules", &[]),
        session
            .get("GTK_MODULES")
            .is_some_and(|m| m.contains("appmenu-gtk-module")),
        msg("doctor.h_relogin_module", &[]),
    );
    add(
        "look",
        msg("doctor.gtk_modules_live", &[]),
        xs("/Gtk/Modules").is_none(),
        Text::plain("mimshel apply look"),
    );
    add(
        "look",
        msg("doctor.gtk_fixes", &[]),
        crate::gtk_fixes::current(),
        Text::plain("mimshel apply look"),
    );
    let gtk4 = home().join(".config/gtk-4.0/gtk.css");
    add(
        "look",
        msg("doctor.gtk4_theme", &[]),
        gtk4.is_symlink()
            && gtk4.exists()
            && std::fs::read_link(&gtk4)
                .is_ok_and(|t| t.to_string_lossy().contains(&cfg.gtk_theme)),
        Text::plain("mimshel apply look"),
    );

    let image = wallpaper.to_string_lossy();
    let outputs = crate::displays::parse(&output_any(&["xrandr", "--query"]));
    let mut active = outputs.iter().filter(|o| o.active).peekable();
    if active.peek().is_none() {
        add(
            "env",
            msg("doctor.wallpaper_no_monitor", &[]),
            false,
            Text::none(),
        );
    }
    for output in active {
        let name = &output.name;
        let actual = xget(
            "xfce4-desktop",
            &format!("/backdrop/screen0/monitor{name}/workspace0/last-image"),
        );
        let value = actual.as_deref().unwrap_or("—");
        let (what, ok) = match &provider {
            Some(provider) => (
                msg(
                    "doctor.wallpaper_external",
                    &[name, provider, &image, value],
                ),
                true,
            ),
            None => (
                msg("doctor.wallpaper_monitor", &[name, &image, value]),
                actual.as_deref() == Some(&*image),
            ),
        };
        add("wallpaper", what, ok, Text::none());
    }

    // Экран входа (LightDM): информационно, не ошибка ни в одном случае.
    let greeter_styled = crate::greeter::is_ours(&read(Path::new(crate::greeter::CONF)));
    add(
        "greeter",
        if greeter_styled {
            msg("doctor.greeter_ours", &[])
        } else {
            msg("doctor.greeter_plain", &[])
        },
        true,
        Text::none(),
    );

    // Crashes in the last week — information, not a failure: like the
    // greeter line, `ok` is always true so `doctor --fix` never tries to
    // "fix" it.
    let (crashes, newest) = crash_week();
    if crashes == 0 {
        add("mimshel", msg("doctor.no_crashes", &[]), true, Text::none());
    } else {
        add(
            "mimshel",
            msg("doctor.crashes", &[&crashes.to_string(), &newest]),
            true,
            msg("doctor.h_crashes", &[]),
        );
    }

    // Строка меню: своя или панель Xfce.
    if cfg.menubar {
        add(
            "panel",
            msg("doctor.panel_not_at_login", &[]),
            (panel_session_slot(PANEL_OFF) || OLD_PANEL_OFF.iter().any(|c| panel_session_slot(c)))
                && !panel_session_slot(&["xfce4-panel"]),
            Text::plain("mimshel apply menubar"),
        );
        add(
            "panel",
            msg("doctor.panel_stopped", &[]),
            !running("xfce4-panel"),
            Text::plain("mimshel apply menubar"),
        );
    } else {
        let ids = xget_list("xfce4-panel", "/panels/panel-1/plugin-ids");
        let have: Vec<String> = ids
            .iter()
            .filter_map(|i| xget("xfce4-panel", &format!("/plugins/plugin-{i}")))
            .collect();
        add(
            "panel",
            msg("doctor.one_panel", &[]),
            xget_list("xfce4-panel", "/panels") == ["1"],
            Text::none(),
        );
        add(
            "panel",
            msg("doctor.panel_plugins", &[]),
            have == PANEL_PLUGINS,
            msg(
                "doctor.h_panel_plugins",
                &[&format!("{PANEL_PLUGINS:?}"), &format!("{have:?}")],
            ),
        );
        add(
            "panel",
            msg("doctor.panel_running", &[]),
            running("xfce4-panel"),
            Text::none(),
        );
        add(
            "panel",
            msg("doctor.panel_at_login", &[]),
            !(panel_session_slot(PANEL_OFF) || OLD_PANEL_OFF.iter().any(|c| panel_session_slot(c))),
            Text::plain("mimshel apply menubar"),
        );
    }

    if cfg.menu_icon == crate::parts::LOGO_NAME {
        add(
            "panel",
            msg("doctor.menu_logo", &[]),
            crate::parts::logo_current(),
            Text::plain("mimshel apply menubar"),
        );
    }
    let masked = output_any(&["systemctl", "--user", "is-enabled", "xfce4-notifyd.service"]).trim()
        == "masked";
    if cfg.notify {
        add(
            "notify",
            msg("doctor.notify_ours", &[]),
            ours(&bus_owner("org.freedesktop.Notifications")),
            Text::plain("mimshel apply notify"),
        );
        add(
            "notify",
            msg("doctor.notifyd_masked", &[]),
            masked,
            Text::plain("mimshel apply notify"),
        );
    } else {
        add(
            "notify",
            msg("doctor.notifyd_unmasked", &[]),
            !masked,
            Text::plain("mimshel apply notify"),
        );
    }
    if cfg.desktop {
        add(
            "desktop",
            msg("doctor.desktop_ours", &[]),
            !running("xfdesktop"),
            Text::plain("mimshel apply desktop"),
        );
        add(
            "desktop",
            msg("doctor.xfdesktop_not_at_login", &[]),
            panel_session_slot(DESKTOP_OFF) && !panel_session_slot(&["xfdesktop"]),
            Text::plain("mimshel apply desktop"),
        );
    } else {
        add(
            "desktop",
            msg("doctor.xfdesktop_running", &[]),
            running("xfdesktop"),
            Text::plain("mimshel apply desktop"),
        );
    }
    if cfg.folders {
        add(
            "folders",
            msg("doctor.thunar_not_kept", &[]),
            panel_session_slot(THUNAR_OFF) && !panel_session_slot(THUNAR_DAEMON),
            Text::plain("mimshel apply folders"),
        );
    }
    add(
        "panel",
        msg("doctor.layouts_loaded", &[]),
        keyboard_ok(),
        msg("doctor.h_layouts", &[]),
    );
    if Path::new("/etc/xdg/autostart/nm-applet.desktop").exists() {
        add(
            "panel",
            msg("doctor.nm_applet", &[]),
            read(&paths.autostart.join("nm-applet.desktop")).contains("--indicator"),
            Text::plain("mimshel apply menubar"),
        );
    }

    // Меню яблока, окна «Программы» и «Поиск».
    let menu_dir = paths.main_menu_items();
    add(
        "menu",
        msg("doctor.main_menu_file", &[]),
        read(&paths.main_menu()) == crate::parts::main_menu_text(&paths),
        Text::plain("mimshel apply launchers"),
    );
    for (id, label, _) in APPLE_MENU {
        add(
            "menu",
            msg("doctor.menu_item", &[label, id]),
            read(&menu_dir.join(format!("{}-{id}.desktop", mimshel_core::names::APP))).contains(
                &format!("Exec={} action {id}\n", exec_word(&paths.shell_bin)),
            ),
            Text::plain("mimshel apply launchers"),
        );
    }
    add(
        "menu",
        msg("doctor.settings_launcher", &[]),
        read(&paths.applications.join("mimshel-settings.desktop"))
            .contains(&format!("Exec={} settings\n", exec_word(&paths.shell_bin))),
        Text::plain("mimshel apply launchers"),
    );
    let apps_desktop = paths
        .applications
        .join(format!("{}.desktop", crate::parts::APPS_DESKTOP));
    add(
        "menu",
        msg("doctor.apps_icon", &[]),
        apps_desktop.exists(),
        Text::none(),
    );
    for s in SHORTCUTS {
        let keys = crate::shortcuts::preferred(s.keys);
        let want = shortcut_command(&paths, s, cfg.part(s.part) == Some(true));
        add(
            "menu",
            msg("doctor.shortcut", &[&keys, &want]),
            xget(
                "xfce4-keyboard-shortcuts",
                &format!("/commands/custom/{keys}"),
            )
            .as_deref()
                == Some(&*want),
            Text::none(),
        );
    }
    let apps_cmd = shortcut_command(&paths, &APPS_SHORTCUT, cfg.apps_panel);
    add(
        "menu",
        msg(
            "doctor.apps_icon_runs",
            &[if cfg.apps_panel {
                mimshel_core::names::APP
            } else {
                "rofi"
            }],
        ),
        read(&apps_desktop).contains(&format!("Exec={apps_cmd}\n")),
        Text::none(),
    );

    // Блокировка экрана и питание.
    add(
        "lock",
        msg("doctor.lock_command", &[]),
        xget("xfce4-session", "/general/LockCommand").as_deref()
            == Some(&*format!("{} lock", shell_word(&paths.shell_bin))),
        Text::plain("mimshel apply lock"),
    );
    let lock_keys = crate::shortcuts::preferred(crate::lock::LOCK_SHORTCUT);
    add(
        "lock",
        msg(
            "doctor.shortcut",
            &[&lock_keys, crate::lock::LOCK_SHORTCUT_COMMAND],
        ),
        xget(
            "xfce4-keyboard-shortcuts",
            &format!("/commands/custom/{lock_keys}"),
        )
        .as_deref()
            == Some(crate::lock::LOCK_SHORTCUT_COMMAND),
        Text::plain("mimshel apply lock"),
    );
    add(
        "lock",
        msg("doctor.pam", &[]),
        crate::lock::pam_service().is_some(),
        msg("doctor.h_pam", &[]),
    );
    let xss = pgrep("^xss-lock(\\s|$)");
    add(
        "lock",
        msg("doctor.xss_running", &[]),
        !xss.is_empty(),
        Text::none(),
    );
    add(
        "lock",
        msg("doctor.xss_in_session", &[]),
        xss.first().is_some_and(|&p| in_desktop_session(p)),
        msg("doctor.h_relogin_or_reboot", &[]),
    );
    // Запущенный xss-lock не перезапускают (урок 3) — новая команда
    // заработает со следующего входа.
    add(
        "lock",
        msg("doctor.xss_calls_us", &[]),
        xss.first().is_some_and(|p| {
            std::fs::read(format!("/proc/{p}/cmdline")).is_ok_and(|c| {
                let c = String::from_utf8_lossy(&c);
                c.contains("mimshel\0lock") || c.contains("shell\0lock")
            })
        }),
        msg("doctor.h_relogin", &[]),
    );
    add(
        "lock",
        msg("doctor.xss_autostart", &[]),
        read(&paths.autostart.join(crate::parts::LOCK_AUTOSTART))
            .contains(&format!("-- {} lock --nofork", exec_word(&paths.shell_bin))),
        Text::plain("mimshel apply lock"),
    );
    add(
        "lock",
        msg("doctor.screensaver_off", &[]),
        read(&paths.autostart.join("xfce4-screensaver.desktop"))
            == crate::parts::screensaver_off_text()
            && !running("xfce4-screensaver"),
        Text::plain("mimshel apply lock"),
    );
    add(
        "lock",
        msg("doctor.screensaver_dbus", &[]),
        read(&crate::lock::screensaver_service()).contains("Exec=/bin/false"),
        Text::plain("mimshel apply lock"),
    );
    let (w, h) = crate::lock::screen_size();
    add(
        "lock",
        msg("doctor.lock_background", &[&w.to_string(), &h.to_string()]),
        mimshel_core::names::dir_in(&home().join(".cache"))
            .join(format!("lock/bg-{w}x{h}.png"))
            .exists(),
        Text::plain("mimshel apply lock"),
    );
    if succeeds(&["systemd-detect-virt", "-q"]) {
        for key in ["inactivity-on-ac", "inactivity-on-battery"] {
            // «Никогда» — 0 (xfce4-power-manager 4.20); 14 — уже через 14 минут.
            add(
                "power",
                msg("doctor.vm_no_sleep", &[key]),
                xget(
                    "xfce4-power-manager",
                    &format!("/xfce4-power-manager/{key}"),
                )
                .as_deref()
                    == Some(crate::parts::SLEEP_NEVER),
                Text::plain("mimshel apply power"),
            );
        }
    }

    // Служба Mimshel.
    if cfg.shell_needed() {
        add(
            "mimshel",
            msg("doctor.program_installed", &[]),
            paths.shell_bin.exists(),
            msg("doctor.h_build", &[]),
        );
        add(
            "mimshel",
            msg("doctor.service_autostart", &[]),
            read(&paths.autostart.join(crate::parts::DAEMON_AUTOSTART))
                == crate::parts::daemon_autostart_text(&paths),
            Text::plain("mimshel apply service"),
        );
        // The guard starts the kept build when the installed one falls at
        // its start (see `kept`). Nothing `apply` can mend: a fixed build is.
        add(
            "build",
            msg("doctor.installed_build", &[]),
            !crate::kept::Kept::new().is_some_and(|k| k.is_bad(&paths.shell_bin)),
            msg("doctor.h_bad_build", &[]),
        );
        let guard = [
            pgrep(r"^(\S*/)?mimshel daemon$"),
            pgrep(r"^(\S*/)?shell daemon$"),
        ]
        .concat();
        add(
            "mimshel",
            msg("doctor.service_running", &[]),
            !guard.is_empty(),
            Text::none(),
        );
        add(
            "mimshel",
            msg("doctor.service_in_session", &[]),
            guard.first().is_some_and(|&p| in_desktop_session(p)),
            msg("doctor.h_service_session", &[]),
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
                msg("doctor.config_file", &[&path.display().to_string()]),
                hint.is_empty(),
                Text::plain(&hint),
            );
        }
        if cfg.menubar {
            for (name, what) in [
                ("org.kde.StatusNotifierWatcher", "doctor.tray_ours"),
                ("com.canonical.AppMenu.Registrar", "doctor.appmenu_ours"),
            ] {
                add(
                    "mimshel",
                    msg(what, &[]),
                    ours(&bus_owner(name)),
                    Text::plain("mimshel apply service"),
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
            msg("doctor.no_orphans", &[]),
            orphans == 0,
            msg("doctor.h_orphans", &[&orphans.to_string()]),
        );
    }

    // Док.
    if cfg.dock {
        add(
            "dock",
            msg("doctor.dock_ours", &[]),
            !running("plank"),
            Text::plain("mimshel apply dock"),
        );
        add(
            "dock",
            msg("doctor.plank_autostart_off", &[]),
            !paths.autostart.join("plank.desktop").exists(),
            Text::plain("mimshel apply dock"),
        );
    } else {
        add(
            "dock",
            msg("doctor.plank_running", &[]),
            running("plank"),
            Text::none(),
        );
        add(
            "dock",
            msg("doctor.dock_autostart", &[]),
            paths.autostart.join("plank.desktop").exists(),
            Text::none(),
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
            msg("doctor.dock_theme", &[]),
            theme.trim().trim_matches('\'') == want,
            Text::plain("mimshel apply dock"),
        );
        let items: Vec<_> = std::fs::read_dir(home().join(".config/plank/dock1/launchers"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "dockitem"))
            .collect();
        add(
            "dock",
            msg("doctor.dock_items", &[]),
            !items.is_empty(),
            Text::none(),
        );
        for item in items {
            let text = read(&item);
            let target = text.rsplit_once("file://").map_or("", |t| t.1.trim());
            add(
                "dock",
                msg(
                    "doctor.dock_item_target",
                    &[&item.file_stem().unwrap_or_default().to_string_lossy()],
                ),
                Path::new(target).exists(),
                msg("doctor.h_dock_item", &[]),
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
        // Applying the theme can fix the stored preference, but cannot
        // repair a missing X server or override a running WM's arguments.
        if c.what_text.key() == "doctor.compositing" {
            continue;
        }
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
/// of `{"part", "key", "what", "ok", "hint"}`, one object per line. `key`
/// names the check whatever the language; `what` and `hint` are Russian.
pub fn json(checks: &[Check]) -> String {
    let lines: Vec<String> = checks
        .iter()
        .map(|c| {
            format!(
                "  {{\"part\": {}, \"key\": {}, \"what\": {}, \"ok\": {}, \"hint\": {}}}",
                json_string(c.part),
                json_string(c.what_text.key()),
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
            ..Check::default()
        }
    }

    #[test]
    fn only_a_third_party_desktop_window_supplies_external_wallpaper() {
        for (kind, class, provider) in [
            (
                "DESKTOP",
                "Wallpaper-gtk-helper",
                Some("Wallpaper-gtk-helper"),
            ),
            ("NORMAL", "Wallpaper-gtk-helper", None),
            ("DESKTOP", "Mimshel", None),
            ("DESKTOP", "Xfdesktop", None),
        ] {
            let props = format!(
                "_NET_WM_WINDOW_TYPE(ATOM) = _NET_WM_WINDOW_TYPE_{kind}\nWM_CLASS(STRING) = \"desktop\", \"{class}\""
            );
            assert_eq!(backdrop_class(&props), provider);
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
    fn only_a_saved_preference_can_be_repaired_by_apply_look() {
        let mut runtime = check("look", false);
        runtime.what_text = msg("doctor.compositing", &[]);
        assert_eq!(fix_parts(&[runtime]), None);
        let mut saved = check("look", false);
        saved.what_text = msg("doctor.compositing_saved", &[]);
        assert_eq!(fix_parts(&[saved]), Some(vec!["look"]));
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
                what_text: msg("doctor.gtk_theme", &["Colloid"]),
                ..Check::default()
            },
            Check {
                part: "config",
                what: "a\\b".into(),
                ok: false,
                hint: "line 1\nline 2\u{1}".into(),
                ..Check::default()
            },
        ];
        assert_eq!(
            json(&checks),
            "[\n  {\"part\": \"look\", \"key\": \"doctor.gtk_theme\", \"what\": \"тема \\\"Colloid\\\"\", \"ok\": true, \"hint\": \"\"},\n  \
             {\"part\": \"config\", \"key\": \"\", \"what\": \"a\\\\b\", \"ok\": false, \"hint\": \"line 1\\nline 2\\u0001\"}\n]\n"
        );
        assert_eq!(
            fix_parts(&[check("dock", false), check("env", false)]),
            None
        );
    }

    #[test]
    fn a_check_reads_the_same_in_russian_and_is_told_in_other_languages() {
        let package = msg("doctor.package", &["zenity"]);
        assert_eq!(package.in_lang(Language::Ru), "пакет zenity");
        assert_eq!(package.in_lang(Language::En), "package zenity");
        let shortcut = msg("doctor.shortcut", &["<Super>l", "xflock4"]);
        assert_eq!(
            shortcut.in_lang(Language::Ru),
            "сочетание <Super>l → xflock4"
        );
        assert_eq!(
            shortcut.in_lang(Language::En),
            "shortcut <Super>l → xflock4"
        );
        // A command is the same everywhere; no text is no text.
        assert_eq!(
            Text::plain("mimshel apply look").in_lang(Language::Zh),
            "mimshel apply look"
        );
        assert_eq!(Text::none().in_lang(Language::En), "");
        assert_eq!(Text::plain("x").key(), "");
        assert_eq!(package.key(), "doctor.package");
    }

    /// Every `doctor.*` key this file names is in the language table, and
    /// the table holds no key that nothing names.
    #[test]
    fn the_keys_here_and_in_the_table_are_the_same() {
        let source = include_str!("doctor.rs");
        let checks = source.split("#[cfg(test)]").next().unwrap();
        let mut named: Vec<&str> = checks
            .split('"')
            .filter(|word| word.starts_with("doctor.") && !word.contains(' '))
            .collect();
        named.sort_unstable();
        named.dedup();
        let mut table: Vec<&str> = mimshel_core::doctor_texts::KEYS.to_vec();
        table.sort_unstable();
        assert_eq!(named, table);
    }
}
