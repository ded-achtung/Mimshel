//! Включить части оболочки или вернуть прежние программы (`mimshel apply`):
//! строка меню или панель Xfce, свой док или Plank, свои уведомления или
//! xfce4-notifyd, окна «Поиск» и «Программы» свои или rofi, оформление, обои,
//! экран блокировки, служба Mimshel.
//!
//! Порядок важен: сначала прежние программы останавливаются, потом
//! перезапускается служба (она занимает имена на шине — трей, меню,
//! уведомления), и только потом запускаются прежние программы, если части
//! возвращены им: служба к этому времени уже отпустила их имена.

use crate::cli_println as println;
use std::path::Path;

use mimshel_core::config::{Config, DockHide};

use crate::paths::{APPS_SHORTCUT, Paths, SHORTCUTS, exec_word, shell_word, shortcut_command};
use crate::sys::{
    DESKTOP_OFF, MANAGED_MARK, OLD_DESKTOP_OFF, OLD_PANEL_OFF, PANEL_OFF, THUNAR_DAEMON,
    THUNAR_OFF, is_managed,
};
use crate::sys::{
    home, keyboard_ok, kill, pgrep, read, remove, run, running, spawn, write_if_changed, xget_list,
    xkb_query, xreset, xset, xset_array,
};

/// Части, которые умеет применять `mimshel apply`.
pub const APPLY_PARTS: &[&str] = &[
    "menubar",
    "dock",
    "notify",
    "desktop",
    "folders",
    "launchers",
    "screenshot",
    "lock",
    "power",
    "icons",
    "look",
    "wallpaper",
    "service",
];

const SESSION: &str = "/sessions/Failsafe";
const NOTIFYD_UNIT: &str = "xfce4-notifyd.service";
/// Автозапуск xss-lock (блокировка по бездействию и перед сном).
pub const LOCK_AUTOSTART: &str = "mimshel-lock.desktop";
/// Он же под прежними именами (до переименования, от macos-look) —
/// заменяется новым.
const OLD_LOCK_AUTOSTARTS: &[&str] = &["shell-lock.desktop", "macos-look-lock.desktop"];
/// Автозапуск службы и он же под прежним именем.
pub const DAEMON_AUTOSTART: &str = "mimshel.desktop";
pub(crate) const OLD_DAEMON_AUTOSTART: &str = "shell-daemon.desktop";
const PLANK_DCONF: &str = "/net/launchpad/plank/docks/dock1/";
/// Значок окна «Программы» в доке и его ярлык (имя ярлыка — от прежнего
/// Launchpad: под ним значок закреплён в доке у тех, кто ставил раньше).
const APPS_ICON: &str = "pop-cosmic-launcher";
pub const APPS_DESKTOP: &str = "macos-launchpad";
/// Ярлык своего Проводника (он же класс его окон) и прежнее имя.
const FOLDER_DESKTOP: &str = "mimshel-folder";
const OLD_FOLDER_DESKTOP: &str = "shell-folder";

/// Свойство модуля панели Xfce: (имя, тип, значение).
type Prop<'a> = (&'a str, &'a str, &'a str);

/// Какие части применить (`all` — все) и что запустить, когда служба уже
/// перезапущена.
struct Plan<'a> {
    config: &'a Config,
    paths: Paths,
    later: Vec<Vec<String>>,
    /// What could not be applied: `apply` reports it instead of success.
    failed: Vec<String>,
}

/// Set the wallpaper outside our own desktop without restarting the
/// service: the xfdesktop backdrop on every monitor (the way back to
/// `parts.desktop = "xfce"`) and the lock-screen background. The
/// service's own desktop picks the new wallpaper up on a reload.
pub fn apply_wallpaper(config: &Config) -> Result<(), String> {
    apply_backdrop_and_lock(config, true)
}

/// The running Mimshel desktop prepares the lock image itself. Only
/// synchronize the Xfce backdrop here, keeping errors visible to the caller.
pub fn apply_backdrop(config: &Config) -> Result<(), String> {
    apply_backdrop_and_lock(config, false)
}

fn apply_backdrop_and_lock(config: &Config, draw_lock: bool) -> Result<(), String> {
    let plan = Plan {
        config,
        paths: Paths::new(),
        later: Vec::new(),
        failed: Vec::new(),
    };
    plan.wallpaper(draw_lock)
}

/// Применить части (пустой список — все). Ошибка до всяких перемен — если нужна
/// служба, а программы Mimshel нет, или не удалась первая копия настроек: тогда
/// ничего не трогаем, чтобы не остаться ни с чем.
pub fn apply(config: &Config, parts: &[&str]) -> Result<(), String> {
    let mut plan = Plan {
        config,
        paths: Paths::new(),
        later: Vec::new(),
        failed: Vec::new(),
    };
    if (config.shell_needed() || parts.contains(&"screenshot")) && !plan.paths.shell_bin.exists() {
        return Err(format!(
            "нет {}: соберите и поставьте программу (cargo build --release; \
             install -m 755 target/release/mimshel ~/.local/bin/)",
            plan.paths.shell_bin.display()
        ));
    }
    // The way back comes first. Only install.sh used to make the copy
    // «original»: after a hand build or a release archive the first apply
    // rewrote the Xfce panel, Plank, the lock command and the power
    // settings with nothing for `mimshel restore` to return to.
    crate::backup::ensure_original().map_err(|e| e.to_string())?;
    let want = |p: &str| parts.is_empty() || parts.contains(&p);
    if want("menubar") {
        plan.menubar();
    }
    if want("dock") {
        plan.dock();
    }
    if want("notify") {
        plan.notify();
    }
    if want("desktop") {
        plan.desktop();
    }
    if want("folders") {
        plan.folders();
    }
    // Значки — до перезапуска службы: тему она читает при запуске.
    if want("icons") {
        plan.icons();
    }
    if want("look") {
        plan.look();
    }
    if want("wallpaper")
        && let Err(e) = plan.wallpaper(true)
    {
        plan.failed.push(e);
    }
    // The standalone screenshot launcher needs no service restart.
    if parts != ["screenshot"] {
        plan.service();
    }
    for args in std::mem::take(&mut plan.later) {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        spawn(&args);
    }
    if want("launchers") {
        plan.launchers();
    }
    if want("screenshot") && plan.paths.shell_bin.is_file() {
        plan.screenshot(parts.contains(&"screenshot") && parts.len() == 1);
    }
    if want("lock") {
        plan.lock();
    }
    if want("power") {
        power();
    }
    match plan.failed.is_empty() {
        true => Ok(()),
        false => Err(plan.failed.join("; ")),
    }
}

impl Plan<'_> {
    fn later(&mut self, args: &[&str]) {
        self.later
            .push(args.iter().map(|a| (*a).to_string()).collect());
    }

    fn menubar(&mut self) {
        tray_apps(&self.paths, &mut self.failed);
        install_logo(&mut self.failed);
        if self.config.menubar {
            println!("▶ Строка меню (своя, Mimshel)");
            panel_at_login(false);
            quit_panel();
            // blueman рисует значок отдельной программой; без панели она могла
            // выйти. Обе его программы на Python — в командной строке сначала python.
            if !pgrep(r"/blueman-applet(\s|$)").is_empty()
                && pgrep(r"/blueman-tray(\s|$)").is_empty()
            {
                self.later(&["blueman-tray"]);
            }
            return;
        }
        println!("▶ Строка меню — панель Xfce");
        panel_at_login(true);
        quit_panel();
        xreset("xfce4-panel", "/panels");
        xreset("xfce4-panel", "/plugins");
        let c = self.config;
        let height = c.menubar_height.to_string();
        let dark = if c.gtk_theme.to_lowercase().contains("light") {
            "false"
        } else {
            "true"
        };
        let font = format!("{} 10", c.font);
        let menu_file = self.paths.main_menu();
        let menu_file = menu_file.to_string_lossy();
        // (модуль, [(свойство, тип, значение)]); номер модуля — место в списке.
        let plugins: Vec<(&str, Vec<Prop>)> = vec![
            (
                "applicationsmenu",
                vec![
                    ("custom-menu", "bool", "true"),
                    ("custom-menu-file", "string", &menu_file),
                    ("button-icon", "string", &c.menu_icon),
                    ("button-title", "string", " "),
                    ("show-button-title", "bool", "false"),
                    ("show-menu-icons", "bool", "false"),
                    ("show-generic-names", "bool", "false"),
                    ("show-tooltips", "bool", "false"),
                ],
            ),
            (
                "appmenu",
                vec![
                    ("bold-application-name", "bool", "true"),
                    ("compact-mode", "bool", "false"),
                    ("expand", "bool", "false"),
                ],
            ),
            (
                "separator",
                vec![("style", "uint", "0"), ("expand", "bool", "true")],
            ),
            (
                "systray",
                vec![("square-icons", "bool", "true"), ("icon-size", "int", "16")],
            ),
            (
                "xkb",
                vec![
                    ("display-type", "uint", "1"),
                    ("display-name", "uint", "1"),
                    ("display-scale", "uint", "80"),
                    ("group-policy", "uint", "0"),
                    ("caps-lock-indicator", "bool", "false"),
                ],
            ),
            ("pulseaudio", vec![]),
            ("power-manager-plugin", vec![]),
            ("notification-plugin", vec![]),
            (
                "separator",
                vec![("style", "uint", "0"), ("expand", "bool", "false")],
            ),
            (
                "clock",
                vec![
                    ("mode", "uint", "2"),
                    ("digital-layout", "uint", "3"),
                    ("digital-time-format", "string", &c.clock_format),
                    ("digital-time-font", "string", &font),
                    ("tooltip-format", "string", "%A, %d %B %Y"),
                ],
            ),
        ];
        let ids: Vec<String> = (1..=plugins.len()).map(|i| i.to_string()).collect();
        let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
        let panel = "/panels/panel-1";
        xset_array("xfce4-panel", "/panels", "int", &["1"]);
        xset("xfce4-panel", "/panels/dark-mode", "bool", dark);
        xset(
            "xfce4-panel",
            &format!("{panel}/position"),
            "string",
            "p=6;x=0;y=0",
        );
        for (key, kind, value) in [
            ("length", "uint", "100"),
            ("position-locked", "bool", "true"),
            ("size", "uint", height.as_str()),
            ("icon-size", "uint", "16"),
            ("enable-struts", "bool", "true"),
        ] {
            xset("xfce4-panel", &format!("{panel}/{key}"), kind, value);
        }
        xset_array("xfce4-panel", &format!("{panel}/plugin-ids"), "int", &ids);
        for (id, (kind, props)) in ids.iter().zip(&plugins) {
            xset(
                "xfce4-panel",
                &format!("/plugins/plugin-{id}"),
                "string",
                kind,
            );
            for (key, t, value) in props {
                xset(
                    "xfce4-panel",
                    &format!("/plugins/plugin-{id}/{key}"),
                    t,
                    value,
                );
            }
        }
        self.later(&["xfce4-panel"]);
    }

    fn dock(&mut self) {
        let plank_autostart = self.paths.autostart.join("plank.desktop");
        if self.config.dock {
            println!("▶ Док (свой, Mimshel)");
            kill("plank");
            remove(&plank_autostart);
            return;
        }
        println!("▶ Док — Plank");
        if crate::sys::which("plank").is_none() {
            println!("✘ Plank не установлен — поставьте: sudo pacman -S plank");
            self.failed.push("Plank не установлен".into());
            return;
        }
        let launchers = home().join(".config/plank/dock1/launchers");
        if let Err(e) = std::fs::create_dir_all(&launchers) {
            println!("✘ Не создать {}: {e}", launchers.display());
            self.failed.push("не записать значки Plank".into());
            return;
        }
        // Значки Plank — его файлы *.dockitem: старые убираем, пишем заново.
        for old in std::fs::read_dir(&launchers)
            .into_iter()
            .flatten()
            .flatten()
        {
            if old.path().extension().is_some_and(|e| e == "dockitem") {
                remove(&old.path());
            }
        }
        let mut items = Vec::new();
        for app in &self.config.dock_apps {
            let Some(desktop) = find_desktop(app) else {
                println!("⚠ Программа «{app}» не найдена, пропускаю");
                continue;
            };
            let name = format!("{app}.dockitem");
            let text = format!(
                "[PlankDockItemPreferences]\nLauncher=file://{}\n",
                desktop.display()
            );
            if let Err(e) = std::fs::write(launchers.join(&name), text) {
                self.failed.push(format!("Не записать значок {name}: {e}"));
                continue;
            }
            items.push(format!("'{name}'"));
        }
        // Тема Plank с тем же именем, что тема окон, если есть; иначе прозрачная.
        let theme = if home()
            .join(".local/share/plank/themes")
            .join(&self.config.gtk_theme)
            .is_dir()
        {
            self.config.gtk_theme.clone()
        } else {
            "Transparent".to_string()
        };
        kill("plank");
        let c = self.config;
        let hide = match c.dock_hide {
            DockHide::Never => "0",
            DockHide::Smart => "1",
            DockHide::Auto => "2",
            DockHide::Maximized => "3",
        };
        for (key, value) in [
            ("dock-items", format!("[{}]", items.join(", "))),
            ("theme", format!("'{theme}'")),
            ("icon-size", c.dock_icon.to_string()),
            ("zoom-enabled", c.dock_zoom.is_some().to_string()),
            ("zoom-percent", c.dock_zoom.unwrap_or(140).to_string()),
            ("hide-mode", hide.to_string()),
            ("position", "'bottom'".into()),
            ("alignment", "'center'".into()),
            ("show-dock-item", "false".into()),
            ("lock-items", "false".into()),
        ] {
            run(&["dconf", "write", &format!("{PLANK_DCONF}{key}"), &value]);
        }
        write(
            &mut self.failed,
            &plank_autostart,
            "[Desktop Entry]\nType=Application\nName=Plank\nExec=plank\n\
             X-GNOME-Autostart-enabled=true\nHidden=false\n",
        );
        self.later(&["plank"]);
    }

    fn notify(&mut self) {
        if let Err(e) = crate::backup::notify::apply(&self.paths, self.config.notify) {
            self.failed.push(format!("xfce4-notifyd.desktop — {e}"));
            return;
        }
        if self.config.notify {
            println!("▶ Уведомления (свои, Mimshel)");
            run(&["systemctl", "--user", "mask", NOTIFYD_UNIT]);
            run(&["systemctl", "--user", "stop", NOTIFYD_UNIT]);
            return;
        }
        println!("▶ Уведомления — xfce4-notifyd");
        run(&["systemctl", "--user", "unmask", NOTIFYD_UNIT]);
        // Запустить, когда служба Mimshel отпустит имя.
        self.later(&["systemctl", "--user", "start", NOTIFYD_UNIT]);
    }

    /// Рабочий стол: свой (обои и меню рисует служба) или xfdesktop. Как с
    /// панелью: строку xfdesktop в списке сеанса меняем на пустую команду —
    /// иначе он запустится при входе и закроет наш стол.
    fn desktop(&mut self) {
        if self.config.desktop {
            println!("▶ Рабочий стол (свой, Mimshel)");
            if let Some(i) = session_slot(&["xfdesktop"]).or_else(|| old_slot(OLD_DESKTOP_OFF)) {
                xset_array(
                    "xfce4-session",
                    &format!("{SESSION}/Client{i}_Command"),
                    "string",
                    DESKTOP_OFF,
                );
            }
            // --quit, а не kill: убитый xfdesktop сеанс Xfce запустил бы снова.
            if running("xfdesktop") {
                run(&["xfdesktop", "--quit"]);
            }
            return;
        }
        println!("▶ Рабочий стол — xfdesktop");
        if let Some(i) = session_slot(DESKTOP_OFF).or_else(|| old_slot(OLD_DESKTOP_OFF)) {
            xreset("xfce4-session", &format!("{SESSION}/Client{i}_Command"));
        }
        if !running("xfdesktop") {
            self.later(&["xfdesktop"]);
        }
    }

    /// Окна папок: свой Проводник (ярлык `mimshel-folder.desktop` открывает
    /// папки через службу и стоит программой для папок) или Thunar.
    fn folders(&mut self) {
        let file = self
            .paths
            .applications
            .join(format!("{FOLDER_DESKTOP}.desktop"));
        let old = self
            .paths
            .applications
            .join(format!("{OLD_FOLDER_DESKTOP}.desktop"));
        if is_managed(&read(&old)) {
            remove(&old);
        }
        if self.config.folders {
            println!("▶ Окна папок — свой Проводник");
            if !write(
                &mut self.failed,
                &file,
                &desktop_entry(
                    "Проводник",
                    &format!("{} folder %U", exec_word(&self.paths.shell_bin)),
                    "system-file-manager",
                    &format!(
                        "Comment=Папки и файлы\nCategories=System;FileTools;FileManager;\n\
                         MimeType=inode/directory;\nStartupWMClass={FOLDER_DESKTOP}\n\
                         {MANAGED_MARK}\n"
                    ),
                ),
            ) {
                return;
            }
            if !run(&[
                "xdg-mime",
                "default",
                &format!("{FOLDER_DESKTOP}.desktop"),
                "inode/directory",
            ]) {
                self.failed
                    .push("xdg-mime не назначил Mimshel для открытия папок".into());
                return;
            }
            // The Thunar daemon kept ~130 MB from login for nothing: like the
            // panel, its session line becomes an empty command. D-Bus still
            // starts Thunar when something asks for it (empty trash).
            if let Some(i) = session_slot(THUNAR_DAEMON) {
                xset_array(
                    "xfce4-session",
                    &format!("{SESSION}/Client{i}_Command"),
                    "string",
                    THUNAR_OFF,
                );
            }
            // A running Thunar is left alone: `thunar -q` would also close
            // windows a person opened. From the next login it is not started.
        } else {
            println!("▶ Окна папок — Thunar");
            if !run(&["xdg-mime", "default", "thunar.desktop", "inode/directory"]) {
                self.failed
                    .push("xdg-mime не назначил Thunar для открытия папок".into());
                return;
            }
            remove(&file);
            if let Some(i) = session_slot(THUNAR_OFF) {
                xreset("xfce4-session", &format!("{SESSION}/Client{i}_Command"));
            }
            if !running("Thunar") {
                self.later(&["Thunar", "--daemon"]);
            }
        }
        if crate::sys::which("update-desktop-database").is_some() {
            run(&[
                "update-desktop-database",
                &self.paths.applications.display().to_string(),
            ]);
        }
    }

    /// Автозапуск службы и перезапуск (она читает настройки при запуске);
    /// если Mimshel ничего не делает — остановить.
    fn service(&mut self) {
        let autostart = self.paths.autostart.join(DAEMON_AUTOSTART);
        let needed = self.config.shell_needed();
        if needed {
            println!("▶ Служба Mimshel");
            if !write(
                &mut self.failed,
                &autostart,
                &daemon_autostart_text(&self.paths),
            ) {
                return;
            }
        } else if let Err(e) = std::fs::remove_file(&autostart)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            self.failed
                .push(format!("Не удалить {}: {e}", autostart.display()));
            return;
        }
        // Keep the existing service and its login entry if the new entry fails.
        let old = self.paths.autostart.join(OLD_DAEMON_AUTOSTART);
        if is_managed(&read(&old)) {
            remove(&old);
        }
        compat_link(&self.paths.shell_bin);
        crate::sys::kill_daemon();
        if needed {
            spawn(&[&self.paths.shell_bin.display().to_string(), "daemon"]);
        } else {
            println!("▶ Служба Mimshel остановлена");
        }
    }

    /// Экран блокировки: `mimshel lock` по команде Xfce (меню, перед сном) и
    /// по бездействию — через xss-lock, которому сигнал даёт заставка X.
    fn lock(&mut self) {
        println!("▶ Экран блокировки");
        if crate::sys::which("xss-lock").is_none() {
            println!("✘ Нет xss-lock — запустите ./install.sh в папке проекта");
            self.failed
                .push("нет xss-lock: блокировка не включена".into());
            return;
        }
        // Without a PAM service every password is refused: a screen locked
        // by us could not be unlocked. Leave the system's own lock in place.
        if crate::lock::pam_service().is_none() {
            println!(
                "✘ В системе нет службы PAM для проверки пароля (login) — блокировка Mimshel не включена"
            );
            self.failed
                .push("нет службы PAM для экрана блокировки".into());
            return;
        }
        // Фон рисуем заранее: при блокировке он будет готов сразу.
        let (w, h) = crate::lock::screen_size();
        match crate::lock::background(&self.config.wallpaper, w, h) {
            Some(bg) => println!("  фон: {}", bg.display()),
            None => println!("  ⚠ фон не нарисован — блокировка будет на тёмном фоне"),
        }
        // The lock command is read by a shell, the autostart entry as a
        // desktop file's `Exec`: one word each, also with a space in the path.
        let bin = shell_word(&self.paths.shell_bin);
        let mut errors = Vec::new();
        let mut set = |channel: &str, prop: &str, kind: &str, value: &str| {
            if !xset(channel, prop, kind, value) {
                errors.push(format!("Xfce не принял {channel} {prop}"));
            }
        };
        set(
            "xfce4-session",
            "/general/LockCommand",
            "string",
            &format!("{bin} lock"),
        );
        // Respect the user's lock key and keep Xfce's other bindings intact.
        set(
            "xfce4-keyboard-shortcuts",
            &format!(
                "/commands/custom/{}",
                crate::shortcuts::preferred(crate::lock::LOCK_SHORTCUT)
            ),
            "string",
            crate::lock::LOCK_SHORTCUT_COMMAND,
        );
        // xfce4-power-manager гасит экран через заставку X, а xss-lock на её
        // включение (и перед сном системы) запускает блокировку.
        let idle = self.config.lock_idle.to_string();
        let off = self.config.lock_screen_off.to_string();
        let pm = "/xfce4-power-manager";
        for k in ["blank-on-ac", "blank-on-battery"] {
            set("xfce4-power-manager", &format!("{pm}/{k}"), "int", &idle);
        }
        for k in [
            "dpms-on-ac-off",
            "dpms-on-battery-off",
            "dpms-on-ac-sleep",
            "dpms-on-battery-sleep",
        ] {
            set("xfce4-power-manager", &format!("{pm}/{k}"), "uint", &off);
        }
        set(
            "xfce4-power-manager",
            &format!("{pm}/dpms-enabled"),
            "bool",
            "true",
        );
        if !errors.is_empty() {
            self.failed.extend(errors);
            return;
        }

        // Do not restart a working watcher (the login session matters).
        // setsid -f can succeed even if its child fails to start.
        if !running("xss-lock") {
            let launched = crate::sys::spawn_checked(&[
                "xss-lock",
                "--transfer-sleep-lock",
                "--",
                &self.paths.shell_bin.to_string_lossy(),
                "lock",
                "--nofork",
            ]);
            let ready = launched
                && (0..20).any(|_| {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    running("xss-lock")
                });
            if !ready {
                self.failed
                    .push("xss-lock не запущен, заставка Xfce оставлена включённой".into());
                return;
            }
        }
        let xss = format!(
            "xss-lock --transfer-sleep-lock -- {} lock --nofork",
            exec_word(&self.paths.shell_bin)
        );
        if !write(
            &mut self.failed,
            &self.paths.autostart.join(LOCK_AUTOSTART),
            &desktop_entry(
                "Блокировка экрана",
                &xss,
                "",
                &format!("NoDisplay=true\n{MANAGED_MARK}\n"),
            ),
        ) {
            return;
        }
        for name in OLD_LOCK_AUTOSTARTS {
            let old = self.paths.autostart.join(name);
            if is_managed(&read(&old)) {
                remove(&old);
            }
        }
        if let Err(e) = self.switch_screensaver() {
            self.failed
                .push(format!("Не переключить заставку Xfce — {e}"));
            return;
        }
        kill("xfce4-screensaver");
    }

    // Keep both ways of starting the stock saver usable if the watcher
    // dies during handover, a write fails or the bus rejects the reload.
    fn switch_screensaver(&self) -> std::io::Result<()> {
        use std::{fs, io};
        let overrides = [
            (
                crate::lock::screensaver_service(),
                crate::lock::screensaver_service_text(),
            ),
            (
                self.paths.autostart.join("xfce4-screensaver.desktop"),
                screensaver_off_text(),
            ),
        ];
        let reload = || {
            run(&[
                "dbus-send",
                "--session",
                "--type=method_call",
                "--dest=org.freedesktop.DBus",
                "/org/freedesktop/DBus",
                "org.freedesktop.DBus.ReloadConfig",
            ])
        };
        let previous = tempfile::tempdir()?;
        let mut changed = Vec::new();
        let result = (|| {
            for (path, text) in &overrides {
                let saved = previous.path().join(path.file_name().unwrap());
                if path.is_symlink() || path.try_exists()? {
                    crate::backup::copy_entry(path, &saved)?;
                }
                if write_if_changed(path, text)
                    .map_err(|e| io::Error::new(e.kind(), format!("{} — {e}", path.display())))?
                {
                    changed.push((path, saved));
                }
            }
            if !reload() {
                return Err(io::Error::other("D-Bus не перечитал службу блокировки"));
            }
            if !running("xss-lock") {
                return Err(io::Error::other(
                    "xss-lock завершился до переключения заставки",
                ));
            }
            Ok(())
        })();
        if result.is_err() && !changed.is_empty() {
            for (path, saved) in changed.iter().rev() {
                let rollback = if saved.is_symlink() || saved.exists() {
                    crate::backup::replace_entry(saved, path)
                } else {
                    fs::remove_file(path)
                };
                if let Err(e) = rollback {
                    return Err(io::Error::other(format!(
                        "{} — {e}. Прежние файлы в {}",
                        path.display(),
                        previous.keep().display()
                    )));
                }
            }
            reload();
        }
        result
    }

    fn screenshot(&mut self, standalone: bool) {
        // Reuse Xfce's desktop id. Existing pins keep working and restore
        // removes the managed override to reveal the system launcher.
        let file = self.paths.applications.join("xfce4-screenshooter.desktop");
        if file.symlink_metadata().is_ok() && !is_managed(&read(&file)) {
            println!("Сохранён пользовательский ярлык {}", file.display());
        } else {
            let entry = desktop_entry(
                "Screenshot",
                &format!("{} screenshot", exec_word(&self.paths.shell_bin)),
                "camera-photo",
                &format!(
                    "Name[ru]=Снимок экрана\nName[zh_CN]=截屏\nName[zh_TW]=螢幕截圖\nCategories=Utility;Graphics;\nKeywords=Screenshot;Capture;Скриншот;Снимок;Mimshel;\n{MANAGED_MARK}\n"
                ),
            );
            if !write(&mut self.failed, &file, &entry) {
                return;
            }
        }
        if let Err(e) = crate::shortcuts::install_capture(&self.paths, standalone) {
            self.failed.push(e);
        }
    }

    /// Search and Apps shortcuts, our application launchers and the logo menu.
    fn launchers(&mut self) {
        self.apple_menu();
        write(
            &mut self.failed,
            &self.paths.applications.join("mimshel-settings.desktop"),
            &desktop_entry(
                "Системные настройки",
                &format!("{} settings", exec_word(&self.paths.shell_bin)),
                "preferences-system",
                &format!("StartupWMClass=mimshel-settings\nCategories=Settings;\n{MANAGED_MARK}\n"),
            ),
        );
        let c = self.config;
        let engine = |ours: bool| if ours { "Mimshel" } else { "rofi" };
        println!(
            "▶ Поиск ({}) и Программы ({})",
            engine(c.search_panel),
            engine(c.apps_panel)
        );
        let apps = shortcut_command(&self.paths, &APPS_SHORTCUT, c.apps_panel);
        // Имя файла прежнее: под ним значок закреплён в доке (`[dock] apps`).
        write(
            &mut self.failed,
            &self
                .paths
                .applications
                .join(format!("{APPS_DESKTOP}.desktop")),
            &desktop_entry(
                "Программы",
                &apps,
                APPS_ICON,
                &format!("NoDisplay=true\n{MANAGED_MARK}\n"),
            ),
        );
        // Our terminal — a normal app in «Программы», «Поиск» and the dock.
        write(
            &mut self.failed,
            &self.paths.applications.join("mimshel-terminal.desktop"),
            &desktop_entry(
                "Терминал Mimshel",
                &format!("{} terminal", exec_word(&self.paths.shell_bin)),
                "utilities-terminal",
                &format!(
                    "GenericName=Терминал\nComment=Командная строка\n\
                     Categories=System;TerminalEmulator;\nKeywords=terminal;shell;консоль;\n\
                     StartupWMClass=mimshel-terminal\n{MANAGED_MARK}\n"
                ),
            ),
        );
        // Список «тип файла → программа» для своих ярлыков: без него копии
        // ярлыков в ~/.local/share/applications заслоняют системные, и папки
        // нечем открыть (gio open).
        if crate::sys::which("update-desktop-database").is_some() {
            run(&[
                "update-desktop-database",
                &self.paths.applications.display().to_string(),
            ]);
        }
        for s in SHORTCUTS {
            let shell = c.part(s.part) == Some(true);
            let command = shortcut_command(&self.paths, s, shell);
            let prop = format!("/commands/custom/{}", crate::shortcuts::preferred(s.keys));
            xset("xfce4-keyboard-shortcuts", &prop, "string", &command);
            // «Часики» у курсора ждут окна от самой команды; окно Mimshel
            // открывает служба, и они крутились бы зря.
            xset(
                "xfce4-keyboard-shortcuts",
                &format!("{prop}/startup-notify"),
                "bool",
                if shell { "false" } else { "true" },
            );
        }
    }
}

/// Надстройка над Colloid: наши правки значков поверх набора, обновления
/// Colloid их не затирают. Сейчас — знак главного меню вместо яблока Apple
/// (`start-here` в Colloid — яблоко).
pub const OVERLAY_THEME: &str = "Colloid-mimshel";
/// Надстройка под прежним именем (до переименования проекта) — её и её
/// готовые PNG рисовал `shell apply icons`; при новом `apply icons` удаляются.
const OLD_OVERLAY_THEMES: &[&str] = &["Colloid-shell", "Colloid-shell-png"];
const OVERLAY_BASE: &str = "Colloid-Dark";
const LOGO_SYMBOLIC_SVG: &str = include_str!("../data/mimshel-logo-symbolic.svg");
/// Значки, которые надстройка берёт из других установленных наборов: (тема,
/// начало имени). Значок сети nm-applet из Colloid неудобен — как в WhiteSur.
const BORROWED: &[(&str, &str)] = &[("WhiteSur-dark", "nm-")];

/// Свой знак меню (планета с кольцом вместо яблока) — в общую тему значков
/// hicolor: его находят и своя строка меню, и панель Xfce.
pub const LOGO_NAME: &str = "mimshel-logo";
const OLD_LOGO_NAME: &str = "shell-logo";
const LOGO_SVG: &str = include_str!("../data/mimshel-logo.svg");

pub fn logo_path() -> std::path::PathBuf {
    home().join(format!(
        ".local/share/icons/hicolor/scalable/apps/{LOGO_NAME}.svg"
    ))
}

/// Is the installed logo the one this program carries? (`doctor`: a file
/// that merely exists may be an older build's.)
pub fn logo_current() -> bool {
    read(&logo_path()) == LOGO_SVG
}

/// The files of the icon overlay that hold our logo.
fn overlay_logos(paths: &Paths) -> [std::path::PathBuf; 2] {
    ["start-here", "start-here-symbolic"].map(|name| {
        paths
            .icons
            .join(OVERLAY_THEME)
            .join(format!("places/scalable/{name}.svg"))
    })
}

/// Does the icon overlay hold the logo this program carries?
pub fn overlay_logo_current(paths: &Paths) -> bool {
    overlay_logos(paths)
        .iter()
        .all(|file| read(file) == LOGO_SYMBOLIC_SVG)
}

/// The autostart entry of the service.
pub fn daemon_autostart_text(paths: &Paths) -> String {
    desktop_entry(
        "Mimshel: строка меню, док, стол, «Поиск» и «Программы»",
        &format!("{} daemon", exec_word(&paths.shell_bin)),
        "",
        &format!("NoDisplay=true\n{MANAGED_MARK}\n"),
    )
}

/// The autostart entry that keeps the Xfce screensaver from starting.
pub fn screensaver_off_text() -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=xfce4-screensaver\nHidden=true\n\
         {MANAGED_MARK}\n"
    )
}

/// The main menu file: the order of the items and the separators.
pub fn main_menu_text(paths: &Paths) -> String {
    let mut layout = Vec::new();
    for (id, _, separator) in crate::paths::APPLE_MENU {
        if *separator {
            layout.push("    <Separator/>".to_string());
        }
        layout.push(format!(
            "    <Filename>{}-{id}.desktop</Filename>",
            mimshel_core::names::APP
        ));
    }
    format!(
        "<!DOCTYPE Menu PUBLIC \"-//freedesktop//DTD Menu 1.0//EN\"\n \"http://www.freedesktop.org/standards/menu-spec/menu-1.0.dtd\">\n\
         <Menu>\n  <Name>Apple</Name>\n  <AppDir>{}</AppDir>\n  \
         <Include><All/></Include>\n  <Layout>\n{}\n  </Layout>\n</Menu>\n",
        paths.main_menu_items().display(),
        layout.join("\n")
    )
}

fn install_logo(failed: &mut Vec<String>) {
    write(failed, &logo_path(), LOGO_SVG);
    // Прежний знак (до переименования проекта) — наш, больше не нужен.
    remove(&logo_path().with_file_name(format!("{OLD_LOGO_NAME}.svg")));
}

/// Прежняя команда `~/.local/bin/shell` — ссылкой на новую: ею ещё вызывают
/// сочетания клавиш, команда блокировки и автозапуск, поставленные до
/// переименования (пока `apply` их не перепишет), и записки людей.
fn compat_link(bin: &Path) {
    let old = bin.with_file_name(mimshel_core::names::OLD);
    if std::fs::read_link(&old).is_ok_and(|t| t == bin.file_name().unwrap_or_default()) {
        return;
    }
    // Replace only what is ours: a link (an older one of ours) or the old
    // program itself. Somebody's own `~/.local/bin/shell` stays, and then
    // there is no link.
    if old.is_symlink() || old_program(&old) {
        let _ = std::fs::remove_file(&old);
    } else if old.exists() {
        return;
    }
    if let Some(name) = bin.file_name()
        && let Err(e) = std::os::unix::fs::symlink(name, &old)
    {
        println!("  ⚠ не создать {} → {}: {e}", old.display(), bin.display());
    }
}

/// Whether `path` is the program from before the rename: a binary (ELF)
/// that carries the name of our menu file.
fn old_program(path: &Path) -> bool {
    std::fs::read(path).is_ok_and(|data| {
        let mark = b"apple.menu";
        data.starts_with(b"\x7fELF") && data.windows(mark.len()).any(|w| w == mark)
    })
}

/// Скопировать в надстройку `overlay` значки темы `src`, имена которых
/// начинаются с `prefix` (ссылки — их содержимым). Вернуть папки, куда что-то
/// легло, с описанием из `index.theme` темы-источника (размер, тип).
fn borrow(
    src: &Path,
    prefix: &str,
    overlay: &Path,
    failed: &mut Vec<String>,
) -> Vec<(String, String)> {
    let index = read(&src.join("index.theme"));
    let section = |name: &str| -> Option<String> {
        let mut lines = index
            .lines()
            .skip_while(|l| l.trim() != format!("[{name}]"));
        lines.next()?;
        let body: Vec<&str> = lines
            .take_while(|l| !l.trim_start().starts_with('['))
            .filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
            .collect();
        Some(body.join("\n") + "\n")
    };
    let dirs = index
        .lines()
        .find_map(|l| l.strip_prefix("Directories="))
        .unwrap_or("");
    let mut out = Vec::new();
    for sub in dirs.split(',').map(str::trim).filter(|d| !d.is_empty()) {
        let Ok(entries) = std::fs::read_dir(src.join(sub)) else {
            continue;
        };
        let mut copied = false;
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.starts_with(prefix) {
                continue;
            }
            // read идёт по ссылкам: копируем саму картинку.
            if let Ok(svg) = std::fs::read_to_string(e.path()) {
                write(failed, &overlay.join(sub).join(&name), &svg);
                copied = true;
            }
        }
        if copied && let Some(body) = section(sub) {
            out.push((sub.to_string(), body));
        }
    }
    out
}

/// «Не засыпать при бездействии» у xfce4-power-manager 4.20 (минуты; 0 —
/// никогда). Не 14: так было «никогда» в старых версиях, а в 4.20 это сон
/// через 14 минут — ВМ засыпала и не просыпалась, будто зависла.
pub const SLEEP_NEVER: &str = "0";

/// В ВМ — без автоматического сна: из него ВМ не просыпается.
fn power() {
    if !crate::actions::in_vm() {
        return;
    }
    println!("▶ ВМ: без автоматического сна");
    for key in ["inactivity-on-ac", "inactivity-on-battery"] {
        xset(
            "xfce4-power-manager",
            &format!("/xfce4-power-manager/{key}"),
            "uint",
            SLEEP_NEVER,
        );
    }
}

/// Мониторы в пикселях: (x, y, ширина, высота) из `xrandr --listmonitors`
/// (строки вида `0: +*eDP-1 2560/344x1440/194+0+0  eDP-1`). Пусто — xrandr
/// не ответил.
pub fn monitor_rects() -> Vec<(i32, i32, u32, u32)> {
    parse_monitors(&crate::sys::output_any(&["xrandr", "--listmonitors"]))
}

fn parse_monitors(text: &str) -> Vec<(i32, i32, u32, u32)> {
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let geo = l.split_whitespace().nth(2)?;
            let (w, rest) = geo.split_once('x')?;
            let w: u32 = w.split('/').next()?.parse().ok()?;
            let (h, pos) = rest.split_once('+')?;
            let h: u32 = h.split('/').next()?.parse().ok()?;
            let (x, y) = pos.split_once('+')?;
            Some((x.parse().ok()?, y.parse().ok()?, w, h))
        })
        .collect()
}

/// Где хранятся свои обои `style`, нарисованные под `w`×`h` пикселей.
pub fn wallpaper_path(style: mimshel_wallpaper::Style, w: u32, h: u32) -> std::path::PathBuf {
    mimshel_core::names::dir_in(&home().join(".local/share"))
        .join(format!("wallpapers/{}-{w}x{h}.png", style.name()))
}

/// Файл обоев: свои (`space`, `waves`, `aurora`) рисуются под экран `w`×`h`
/// один раз и хранятся в `~/.local/share/mimshel/wallpapers`; иначе — путь к
/// картинке как есть. Нарисовать не вышло или файла нет — `None`.
pub fn wallpaper_file(value: &str, w: i64, h: i64) -> Option<std::path::PathBuf> {
    if mimshel_core::wallpaper::video(value)
        || Path::new(value)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("webp"))
    {
        return crate::movie::poster(Path::new(value));
    }
    let Some(style) = mimshel_wallpaper::Style::parse(value) else {
        let path = std::path::PathBuf::from(value);
        return path.is_file().then_some(path);
    };
    let (w, h) = (u32::try_from(w).ok()?, u32::try_from(h).ok()?);
    let out = wallpaper_path(style, w, h);
    if wallpaper_drawn(&out) {
        return Some(out);
    }
    let png = mimshel_wallpaper::draw(style, w, h)?.encode_png().ok()?;
    std::fs::create_dir_all(out.parent()?).ok()?;
    let mut tmp = tempfile::NamedTempFile::new_in(out.parent()?).ok()?;
    std::io::Write::write_all(&mut tmp, &png).ok()?;
    tmp.persist(&out).ok()?;
    // Without the note the picture is taken for revision 1 and drawn again
    // at the next start: slower, never wrong.
    let _ = std::fs::write(revision_note(&out), mimshel_wallpaper::REVISION.to_string());
    Some(out)
}

/// The note next to a drawn wallpaper: the revision of the drawing it was
/// made by.
fn revision_note(picture: &Path) -> std::path::PathBuf {
    picture.with_extension("rev")
}

/// Is the own wallpaper at `picture` there and drawn by this program's
/// revision of the drawing? "Drawn once" is not enough: a picture kept from
/// an older revision would hide every later change of the drawing. A
/// picture without a note was drawn before notes existed, by revision 1.
pub fn wallpaper_drawn(picture: &Path) -> bool {
    let by = std::fs::read_to_string(revision_note(picture))
        .ok()
        .and_then(|text| text.trim().parse::<u32>().ok())
        .unwrap_or(1);
    picture.exists() && by == mimshel_wallpaper::REVISION
}

impl Plan<'_> {
    /// Тема окон и программ (GTK, xfwm4, GTK4) и курсор.
    fn look(&mut self) {
        let c = self.config;
        println!(
            "▶ Оформление: окна {}, курсор {}",
            c.gtk_theme, c.cursor_theme
        );
        // Ours in ~/.themes, or any installed one (/usr/share/themes…): the
        // settings window offers them all.
        let Some(theme_dir) = crate::themes::gtk_theme_dir(&c.gtk_theme) else {
            let why = format!("нет темы окон {}", c.gtk_theme);
            println!(
                "✘ Нет темы {} — поставьте её (Colloid: \
                 https://github.com/vinceliuice/Colloid-gtk-theme)",
                c.gtk_theme
            );
            self.failed.push(why);
            return;
        };
        xset("xsettings", "/Net/ThemeName", "string", &c.gtk_theme);
        xset("xfwm4", "/general/theme", "string", &c.gtk_theme);
        xset(
            "xsettings",
            "/Gtk/CursorThemeName",
            "string",
            &c.cursor_theme,
        );
        xset("xsettings", "/Gtk/CursorThemeSize", "int", "24");
        // Шрифт и сглаживание, как в macOS: мягкие края, лёгкая подгонка.
        let font = format!("{} 10", c.font);
        xset("xsettings", "/Gtk/FontName", "string", &font);
        xset("xsettings", "/Xft/Antialias", "int", "1");
        xset("xsettings", "/Xft/HintStyle", "string", "hintslight");
        xset("xsettings", "/Xft/RGBA", "string", "rgb");
        // Меню программ — в строке меню. Модуль appmenu подключается при входе
        // (GTK_MODULES); через xsettings /Gtk/Modules — нельзя, роняет
        // запущенные программы (урок 4).
        xreset("xsettings", "/Gtk/Modules");
        xset("xsettings", "/Gtk/ShellShowsMenubar", "bool", "true");
        // Терминалу нужна своя строка меню — иначе отдавать наверх нечего.
        xset("xfce4-terminal", "/misc-menubar-default", "bool", "true");
        // Окна: заголовок по центру, кнопки слева, тени и прозрачность.
        let title = format!("{} Semi-Bold 10", c.font);
        xset("xfwm4", "/general/title_font", "string", &title);
        xset("xfwm4", "/general/title_alignment", "string", "center");
        xset("xfwm4", "/general/button_layout", "string", "CHM|");
        xset("xfwm4", "/general/use_compositing", "bool", "true");
        xset("xfwm4", "/general/show_dock_shadow", "bool", "false");
        // Alt belongs to programs: Blender and Houdini turn the view with
        // Alt and the mouse, and xfwm4's default (easy_click = Alt) dragged
        // the whole window instead. Windows move with Super and the mouse.
        xset("xfwm4", "/general/easy_click", "string", "Super");
        // Maximized windows keep their side borders: a program that caps its
        // size at the screen minus the frame (Houdini) could not be maximized
        // without them — xfwm4 refuses a size above the program's maximum.
        xset("xfwm4", "/general/borderless_maximize", "bool", "false");
        // Alt+Tab как в macOS и Windows: выбор виден только в окошке
        // переключения (с миниатюрами), окна по пути не выходят вперёд и не
        // обводятся рамкой-силуэтом; выбранное выходит, когда отпустили Alt.
        xset("xfwm4", "/general/cycle_preview", "bool", "true");
        xset("xfwm4", "/general/cycle_raise", "bool", "false");
        xset("xfwm4", "/general/cycle_draw_frame", "bool", "false");
        // Курсор для X11 и программ не на GTK — тема «default».
        write(
            &mut self.failed,
            &self.paths.icons.join("default/index.theme"),
            &format!("[Icon Theme]\nInherits={}\n", c.cursor_theme),
        );
        // Ссылки GTK4 принадлежат Shell только при наличии записи о них.
        crate::gtk_links::apply(&theme_dir);
        // Рамка выделения в Проводнике — без обрывков скругления.
        // Проводник работает службой (`thunar --daemon`): закрытые окна её не
        // останавливают, и новые правила он прочтёт только после `thunar -q`.
        if crate::gtk_fixes::apply() {
            println!("  Проводник увидит изменения после перезапуска: thunar -q");
        }
        crate::terminal::apply(&c.terminal, &self.paths.shell_bin);
    }

    /// Обои на все мониторы (и фон блокировки — из них же).
    fn wallpaper(&self, draw_lock: bool) -> Result<(), String> {
        let (w, h) = crate::lock::screen_size();
        println!("▶ Обои: {} ({w}x{h})", self.config.wallpaper);
        let Some(file) = wallpaper_file(&self.config.wallpaper, w, h) else {
            return Err(format!(
                "Обои «{}» не нарисованы и не найдены",
                self.config.wallpaper
            ));
        };
        let file = file.display().to_string();
        let mut failed = Vec::new();
        for m in crate::sys::monitors() {
            let base = format!("/backdrop/screen0/{m}/workspace0");
            for (name, kind, value) in [
                ("last-image", "string", file.as_str()),
                ("image-style", "int", "5"),
                ("color-style", "int", "0"),
            ] {
                let key = format!("{base}/{name}");
                if !xset("xfce4-desktop", &key, kind, value) {
                    failed.push(key);
                }
            }
        }
        if draw_lock {
            match crate::lock::background(&self.config.wallpaper, w, h) {
                Some(bg) => println!("  фон блокировки: {}", bg.display()),
                None => println!("  ⚠ фон блокировки не нарисован"),
            }
        }
        if failed.is_empty() {
            Ok(())
        } else {
            Err(format!("Не применить обои Xfce: {}", failed.join(", ")))
        }
    }

    /// Тема значков для всех программ (xsettings) и, если выбрана наша
    /// надстройка над Colloid, — сама надстройка.
    fn icons(&mut self) {
        let theme = &self.config.icon_theme;
        println!("▶ Значки: {theme}");
        if theme == OVERLAY_THEME {
            for old in OLD_OVERLAY_THEMES {
                let dir = self.paths.icons.join(old);
                if dir.join("index.theme").exists() {
                    let _ = std::fs::remove_dir_all(&dir);
                }
            }
            let base = self.paths.icons.join(OVERLAY_BASE);
            if !base.join("index.theme").exists() {
                self.failed
                    .push(format!("нет набора значков {OVERLAY_BASE}"));
                println!(
                    "✘ Нет набора {OVERLAY_BASE} в {} — поставьте Colloid: \
                     https://github.com/vinceliuice/Colloid-icon-theme",
                    self.paths.icons.display()
                );
                return;
            }
            let dir = self.paths.icons.join(OVERLAY_THEME);
            let mut dirs = vec!["places/scalable".to_string()];
            let mut sections = String::from(
                "[places/scalable]\nContext=Places\nSize=48\nMinSize=8\nMaxSize=512\n\
                 Type=Scalable\n",
            );
            for (theme, prefix) in BORROWED {
                for (sub, section) in borrow(
                    &self.paths.icons.join(theme),
                    prefix,
                    &dir,
                    &mut self.failed,
                ) {
                    if !dirs.contains(&sub) {
                        sections.push_str(&format!("\n[{sub}]\n{section}"));
                        dirs.push(sub);
                    }
                }
            }
            write(
                &mut self.failed,
                &dir.join("index.theme"),
                &format!(
                    "[Icon Theme]\nName={OVERLAY_THEME}\n\
                     Comment=Colloid с правками shell (свой знак вместо яблока)\n\
                     Inherits={OVERLAY_BASE},hicolor,breeze\n\
                     Directories={}\n\n{sections}",
                    dirs.join(",")
                ),
            );
            // Одна залитая фигура: GTK перекрашивает одноцветные значки,
            // заливая все фигуры, — маски и линии при этом ломаются.
            for file in overlay_logos(&self.paths) {
                write(&mut self.failed, &file, LOGO_SYMBOLIC_SVG);
            }
            let png = crate::png_icons::theme_name(OVERLAY_THEME);
            if !self.config.png_icons {
                // Выключили — тема снова SVG, готовые картинки не нужны.
                xset("xsettings", "/Net/IconThemeName", "string", theme);
                let _ = std::fs::remove_dir_all(self.paths.icons.join(&png));
                return;
            }
            // Программам GTK — готовые PNG: SVG они грузят в ~10 раз дольше
            // (урок 24). Сама служба рисует SVG сама и берёт обычную тему.
            let start = std::time::Instant::now();
            let apps: Vec<String> = mimshel_apps::load_all(&mimshel_apps::Settings::from_env())
                .into_iter()
                .filter_map(|a| a.icon)
                .collect();
            let stats = crate::png_icons::build(
                &self.paths.icons,
                OVERLAY_THEME,
                &[OVERLAY_THEME, OVERLAY_BASE],
                &apps,
            );
            if crate::sys::which("gtk-update-icon-cache").is_some() {
                run(&[
                    "gtk-update-icon-cache",
                    "-f",
                    "-q",
                    &self.paths.icons.join(&png).display().to_string(),
                ]);
            }
            println!(
                "  готовые PNG для программ: нарисовано {}, уже были {}, оставлено в SVG {} \
                 ({:.1} с)",
                stats.drawn,
                stats.kept,
                stats.skipped,
                start.elapsed().as_secs_f32()
            );
            xset("xsettings", "/Net/IconThemeName", "string", &png);
            return;
        }
        xset("xsettings", "/Net/IconThemeName", "string", theme);
    }

    /// Меню яблока: ярлыки `mimshel action …` и файл меню freedesktop с их
    /// порядком и разделителями (его читают и своя строка меню, и панель Xfce).
    fn apple_menu(&mut self) {
        let dir = self.paths.main_menu_items();
        let bin = exec_word(&self.paths.shell_bin);
        let mut wanted = Vec::new();
        for (id, label, _) in crate::paths::APPLE_MENU {
            let file = format!("{}-{id}.desktop", mimshel_core::names::APP);
            write(
                &mut self.failed,
                &dir.join(&file),
                &desktop_entry(label, &format!("{bin} action {id}"), "", ""),
            );
            wanted.push(file);
        }
        // Папку не пересоздаём: панель Xfce следит за ней. Лишнее — убрать.
        for old in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            if !wanted
                .iter()
                .any(|w| *w == old.file_name().to_string_lossy())
            {
                remove(&old.path());
            }
        }
        write(
            &mut self.failed,
            &self.paths.main_menu(),
            &main_menu_text(&self.paths),
        );
    }
}

fn write(failed: &mut Vec<String>, path: &Path, text: &str) -> bool {
    if let Err(e) = write_if_changed(path, text) {
        failed.push(format!("Не записать {}: {e}", path.display()));
        return false;
    }
    true
}

fn desktop_entry(name: &str, exec: &str, icon: &str, extra: &str) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nVersion=1.0\nName={name}\nExec={exec}\n\
         Icon={icon}\nTerminal=false\n{extra}"
    )
}

fn find_desktop(app: &str) -> Option<std::path::PathBuf> {
    [
        home().join(".local/share/applications"),
        "/usr/share/applications".into(),
        "/var/lib/flatpak/exports/share/applications".into(),
        home().join(".local/share/flatpak/exports/share/applications"),
    ]
    .into_iter()
    .map(|d| d.join(format!("{app}.desktop")))
    .find(|f| f.exists())
}

/// Строка списка запуска сеанса с такой командой.
fn session_slot(command: &[&str]) -> Option<usize> {
    let count: usize = crate::sys::xget("xfce4-session", &format!("{SESSION}/Count"))
        .and_then(|c| c.parse().ok())
        .unwrap_or(0);
    (0..count)
        .find(|i| xget_list("xfce4-session", &format!("{SESSION}/Client{i}_Command")) == command)
}

/// Строка списка запуска сеанса с одной из прежних пометок.
fn old_slot(list: &[&[&str]]) -> Option<usize> {
    list.iter().find_map(|command| session_slot(command))
}

/// Запускать ли панель Xfce при входе: её строку в списке сеанса меняем на
/// пустую команду или сбрасываем к системной (там xfce4-panel).
fn panel_at_login(on: bool) {
    if on {
        if let Some(i) = session_slot(PANEL_OFF).or_else(|| old_slot(OLD_PANEL_OFF)) {
            xreset("xfce4-session", &format!("{SESSION}/Client{i}_Command"));
        }
    } else if let Some(i) = session_slot(&["xfce4-panel"]).or_else(|| old_slot(OLD_PANEL_OFF)) {
        xset_array(
            "xfce4-session",
            &format!("{SESSION}/Client{i}_Command"),
            "string",
            PANEL_OFF,
        );
    }
}

fn quit_panel() {
    if !running("xfce4-panel") {
        return;
    }
    run(&["xfce4-panel", "--quit"]);
    for _ in 0..50 {
        if !running("xfce4-panel") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    keep_keyboard_layouts();
}

/// Панель Xfce при выходе иногда оставляет одну раскладку (урок 15) — вернуть все.
fn keep_keyboard_layouts() {
    if keyboard_ok() {
        return;
    }
    restore_layouts();
    println!("⚠ Раскладки клавиатуры восстановлены после остановки панели");
}

/// Вернуть все раскладки виртуальной клавиатуре XTEST, если у неё их нет
/// (после входа — урок 18). Служба делает это при запуске; `true` — вернула.
pub fn fix_virtual_keyboard() -> bool {
    if crate::sys::virtual_keyboard_ok() {
        return false;
    }
    restore_layouts();
    true
}

/// Применить раскладки из настроек X заново (`setxkbmap` — всем клавиатурам).
fn restore_layouts() {
    let rules = xkb_query("rules");
    let model = xkb_query("model");
    let layout = xkb_query("layout");
    let options = xkb_query("options");
    let mut args = vec![
        "setxkbmap",
        "-rules",
        if rules.is_empty() { "evdev" } else { &rules },
        "-model",
        if model.is_empty() { "pc105" } else { &model },
        "-layout",
        &layout,
        "-option",
        "",
    ];
    for opt in options.split(',').filter(|o| !o.is_empty()) {
        args.extend(["-option", opt]);
    }
    run(&args);
}

/// Значки трея — современным способом (StatusNotifierItem): его понимают и
/// своя строка меню, и панель Xfce. nm-applet для этого нужен `--indicator`.
fn tray_apps(paths: &Paths, failed: &mut Vec<String>) {
    let system = Path::new("/etc/xdg/autostart/nm-applet.desktop");
    if let Ok(text) = std::fs::read_to_string(system) {
        let mut text: String = text
            .lines()
            .map(|l| {
                if l.trim_end() == "Exec=nm-applet" {
                    "Exec=nm-applet --indicator"
                } else {
                    l
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        if !is_managed(&text) {
            text = format!("{}\n{MANAGED_MARK}", text.trim_end_matches('\n'));
        }
        text.push('\n');
        write(failed, &paths.autostart.join("nm-applet.desktop"), &text);
    }
    let running = crate::sys::output(&[
        "pgrep",
        "-u",
        &crate::sys::uid().to_string(),
        "-a",
        "-x",
        "nm-applet",
    ])
    .unwrap_or_default();
    if !running.trim().is_empty() && !running.contains("--indicator") {
        kill("nm-applet");
        std::thread::sleep(std::time::Duration::from_millis(500));
        spawn(&["nm-applet", "--indicator"]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_autostart_is_reported_before_restart() {
        let home = tempfile::tempdir().unwrap();
        let mut paths = Paths::new();
        paths.autostart = home.path().join("autostart");
        paths.shell_bin = home.path().join("mimshel");
        std::fs::write(&paths.autostart, "not a directory").unwrap();
        let config = Config::from_toml("[parts]\nfolders=\"mimshel\"\n");
        assert!(config.shell_needed());
        let mut plan = Plan {
            config: &config,
            paths,
            later: vec![],
            failed: vec![],
        };
        plan.service();
        assert_eq!(plan.failed.len(), 1);
        assert!(plan.failed[0].contains(DAEMON_AUTOSTART));
        assert_eq!(
            std::fs::read_to_string(plan.paths.autostart).unwrap(),
            "not a directory"
        );
    }

    #[test]
    fn a_wallpaper_from_another_revision_is_not_drawn() {
        let dir =
            std::env::temp_dir().join(format!("mimshel-wallpaper-rev-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let picture = dir.join("space-1920x1080.png");
        let note = revision_note(&picture);
        let now = mimshel_wallpaper::REVISION;
        assert!(!wallpaper_drawn(&picture), "no picture");
        std::fs::write(&picture, b"png").unwrap();
        // Pictures drawn before the notes existed are revision 1.
        assert_eq!(wallpaper_drawn(&picture), now == 1);
        std::fs::write(&note, now.to_string()).unwrap();
        assert!(wallpaper_drawn(&picture));
        std::fs::write(&note, (now + 1).to_string()).unwrap();
        assert!(!wallpaper_drawn(&picture), "another revision's picture");
        std::fs::remove_file(&picture).unwrap();
        std::fs::write(&note, now.to_string()).unwrap();
        assert!(!wallpaper_drawn(&picture), "a note without its picture");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn main_menu_lists_every_item_in_order() {
        let paths = Paths::new();
        let text = main_menu_text(&paths);
        let mut from = 0;
        for (id, ..) in crate::paths::APPLE_MENU {
            let item = format!(
                "<Filename>{}-{id}.desktop</Filename>",
                mimshel_core::names::APP
            );
            let at = text[from..]
                .find(&item)
                .unwrap_or_else(|| panic!("{item} is missing or out of order"));
            from += at + item.len();
        }
        assert_eq!(
            text.matches("<Separator/>").count(),
            crate::paths::APPLE_MENU
                .iter()
                .filter(|(.., separator)| *separator)
                .count()
        );
    }

    #[test]
    fn monitors_from_xrandr() {
        let text = "Monitors: 2\n 0: +*eDP-1 2560/344x1440/194+0+0  eDP-1\n \
                    1: +HDMI-1 1920/530x1080/300+2560+0  HDMI-1\n";
        assert_eq!(
            parse_monitors(text),
            [(0, 0, 2560, 1440), (2560, 0, 1920, 1080)]
        );
        assert_eq!(
            parse_monitors("Monitors: 1\n 0: +Virtual-1 1104/292x846/224+0+0  Virtual-1\n"),
            [(0, 0, 1104, 846)]
        );
        assert!(parse_monitors("").is_empty());
    }
}
