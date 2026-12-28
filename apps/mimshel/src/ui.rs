//! Окна оболочки на экране — «Поиск» и «Программы»: служба (`mimshel daemon`)
//! или разовый запуск.
//!
//! Служба заранее загружает шрифты, иконки и список программ и ждёт команды
//! через сокет `$XDG_RUNTIME_DIR/mimshel.sock`; поэтому окна открываются сразу.
//! Без службы `mimshel search` / `mimshel apps` делают всё сами —
//! медленнее, но работают. Открыто не больше одного окна: открытие одного
//! закрывает другое.

use std::io::Write;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use mimshel_apps::{App, Settings, Watcher};
use mimshel_core::config::Config;
use mimshel_icons::Icons;
use mimshel_launcher::{Action, AppsPanel, Grid, SearchPanel, backdrop};
use mimshel_render::Canvas;
use mimshel_text::Fonts;
use tiny_skia::Pixmap;

use crate::desktop_ui::DesktopUi;
use crate::dock_ui::DockUi;
use crate::folder_ui::FolderUi;
use crate::level_osd::LevelOsd;
use crate::menubar_ui::MenubarUi;
use crate::notify_ui::NotifyUi;
use crate::overview::{Overview, Response};
use crate::platform::{Display, Event, Key, KeyPress, Popup};
use mimshel_core::trackpad::{Action as PadAction, Gesture, Trackpad};

pub(crate) type Result<T> = crate::platform::Result<T>;

/// Иконки программ в списке «Поиска» — такого размера (см. его оформление).
const ROW_ICON: u32 = 26;
/// «Поиск» стоит на этой доле высоты экрана сверху, как в macOS.
const TOP: f32 = 0.22;
/// Сколько ждать перерисовки композитора после того, как окно спрятано.
const SETTLE: std::time::Duration = std::time::Duration::from_millis(60);

/// Какое окно.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    /// Окно «Поиск».
    Search,
    /// Окно «Программы».
    Apps,
    Overview,
}

impl Panel {
    /// Имя команды — и в командной строке, и в сокете.
    pub fn name(self) -> &'static str {
        match self {
            Panel::Search => "search",
            Panel::Apps => "apps",
            Panel::Overview => "overview",
        }
    }

    /// По имени команды. Прежние имена (`spotlight`, `launchpad`) тоже: ими
    /// ещё вызывают окна сочетания клавиш, поставленные до переименования.
    pub fn parse(s: &str) -> Option<Panel> {
        match s {
            "search" | "spotlight" => Some(Panel::Search),
            "apps" | "launchpad" => Some(Panel::Apps),
            "overview" => Some(Panel::Overview),
            _ => None,
        }
    }
}

pub(crate) enum Msg {
    WallpaperDecoder(UnixStream),
    X(Event),
    /// Открыть или закрыть окно.
    Toggle(Panel),
    /// Список программ изменился (все ярлыки, вместе с `NoDisplay`).
    Apps(Vec<App>),
    /// Кадр анимации дока.
    Tick,
    /// Корзина стала полной (`true`) или пустой.
    Trash(bool),
    /// Часы в строке меню (новая минута).
    Clock(String, crate::menubar_ui::Today),
    /// Звук, батарея, «Не беспокоить» изменились.
    Sound(Option<mimshel_menubar::status::Sound>),
    Backlight(Option<u32>),
    Control(mimshel_menubar::Network, Option<bool>),
    Battery(Option<mimshel_menubar::status::Battery>),
    Dnd(bool),
    /// Значки трея или меню значка.
    Tray(mimshel_dbus::TrayUpdate),
    /// Сеть для окошка сети (Wi-Fi, провод, сети рядом).
    Net(mimshel_menubar::NetState),
    /// Подключение к сети Wi-Fi закончилось: имя и ошибка, если была.
    NetDone(String, Option<String>),
    /// Bluetooth: адаптер и устройства (`None` — адаптера или службы нет).
    Bluetooth(Option<mimshel_dbus::bluetooth::BtState>),
    /// Глобальное меню активного окна.
    AppMenu(mimshel_dbus::AppMenuUpdate),
    /// Уведомление пришло или программа его закрыла.
    Notify(mimshel_dbus::notify::NotifyEvent),
    /// Щёлкнули по колокольчику — открыть или закрыть центр уведомлений.
    ToggleCenter,
    /// Полный набор шрифтов загружен (вместо быстрого, с одним семейством).
    Fonts(Box<Fonts>),
    /// Рабочему столу — из его потоков (обои, миниатюры, выбранный файл).
    Desktop(Box<crate::desktop_ui::DesktopMsg>),
    /// Окнам папок — из их потоков (список файлов).
    Folder(Box<crate::folder_ui::FolderMsg>),
    /// Открыть папку в окне (команда `mimshel folder`, двойной щелчок на столе).
    OpenFolder(PathBuf),
    /// Hot reload (v2): re-read the config file and redraw the
    /// daemon UI in the new language / wallpaper, without exiting.
    /// Sent by the `reload` socket command and by the config watcher.
    Reload,
    ConfigLoaded(u64, Box<Config>),
    /// Показать «Об этом компьютере» (команда `about` через сокет).
    ShowAbout,
    /// Сведения для «Об этом компьютере» собраны.
    About(Box<mimshel_setup::actions::About>),
    TransferStarted(crate::transfer_job::Handle),
    TransferTick,
    Progress(String, Option<u8>),
    /// Перенос брошенных файлов закончен — сообщить источнику (XDND).
    DropFinished {
        ticket: u64,
        success: bool,
    },
}

impl Msg {
    /// Что за сообщение — для журнала замеров.
    fn name(&self) -> String {
        match self {
            Msg::X(ev) => format!("X {ev:?}"),
            Msg::Toggle(_) => "окно".into(),
            Msg::Apps(_) => "программы".into(),
            Msg::Tick => "кадр".into(),
            Msg::Trash(_) => "корзина".into(),
            Msg::Clock(..) => "часы".into(),
            Msg::Sound(_)
            | Msg::Backlight(_)
            | Msg::Control(..)
            | Msg::Battery(_)
            | Msg::Dnd(_) => "состояние".into(),
            Msg::Tray(_) => "трей".into(),
            Msg::Bluetooth(_) => "bluetooth".into(),
            Msg::Net(_) | Msg::NetDone(..) => "сеть".into(),
            Msg::AppMenu(_) => "меню программы".into(),
            Msg::Notify(_) | Msg::ToggleCenter => "уведомления".into(),
            Msg::Fonts(_) => "шрифты".into(),
            Msg::Desktop(_) => "стол".into(),
            Msg::Folder(_) => "окно папки".into(),
            Msg::OpenFolder(_) => "открыть папку".into(),
            Msg::WallpaperDecoder(_) => "декодер обоев".into(),
            Msg::Reload | Msg::ConfigLoaded(..) => "перезагрузка настроек".into(),
            Msg::ShowAbout | Msg::About(_) => "об этом компьютере".into(),
            Msg::Progress(..) | Msg::TransferStarted(_) | Msg::TransferTick => {
                "transfer progress".into()
            }
            Msg::DropFinished { .. } => "перенос".into(),
        }
    }
}

/// Настройки из своего файла (`MIMSHEL_CONFIG` — другой файл, для проверок).
/// Файла ещё нет — он создаётся из значений по умолчанию.
pub fn load_config() -> Config {
    match config_path() {
        Some(path) => config_store(path).load(),
        None => Config::default(),
    }
}

/// The settings as the file has them now, for a quick look on the main
/// thread (launching an app: is it set to the discrete GPU?). No lock and
/// no writes: the file is replaced atomically, so a read sees a whole
/// version. A file that does not pass the check goes the full way.
fn quick_config() -> Config {
    config_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .filter(|text| mimshel_core::config::toml_error(text).is_none())
        .map(|text| Config::from_toml(&text))
        .unwrap_or_else(load_config)
}

/// The terminal command from settings, ready to run: `mimshel …` (our own
/// terminal) becomes the full path of this program — the session's PATH
/// may not include `~/.local/bin`.
pub fn terminal_command(config: &Config) -> Vec<String> {
    let mut cmd = config.terminal.clone();
    if cmd.first().map(String::as_str) == Some(mimshel_core::names::APP) {
        cmd[0] = crate::guard::own_exe().display().to_string();
    }
    cmd
}

/// Run a command detached from us: stdio to null, its own process group, and
/// a thread waits for it to exit — otherwise finished children would stay
/// zombies in a long-running process (the daemon, a terminal window).
pub fn spawn_detached(mut cmd: Command) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0);
    mimshel_apps::launch::without_service_env(&mut cmd);
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Запустить программу: на видеокарте NVIDIA, если так выбрано в настройках
/// или просит ярлык. Настройки читаются заново — галочку в доке могли
/// переключить только что.
pub fn launch_app(app: &App, terminal: &[String]) -> std::io::Result<u32> {
    let dgpu = quick_config().on_dgpu(&app.id, app.prefers_dgpu);
    app.launch(terminal, dgpu)
}

pub use mimshel_setup::config_store::config_store;

/// Файл настроек: из `MIMSHEL_CONFIG` или `~/.config/mimshel/config.toml`.
pub fn config_path() -> Option<PathBuf> {
    mimshel_core::config::path()
}

/// Только ярлыки, видимые в меню, — для «Поиска» и «Программ».
fn visible(apps: &[App]) -> Vec<App> {
    apps.iter().filter(|a| !a.no_display).cloned().collect()
}

/// Просит службу открыть папку в окне. `false` — службы нет.
pub fn ask_daemon_folder(path: &std::path::Path) -> bool {
    let Some(command) = crate::ipc::folder_command(path) else {
        return false;
    };
    crate::ipc::socket_path()
        .and_then(UnixStream::connect)
        .and_then(|mut s| s.write_all(command.as_bytes()))
        .is_ok()
}

/// Просит службу перечитать настройки и перерисоваться (v2 hot reload).
/// `false` — службы нет.
pub fn ask_daemon_reload() -> bool {
    crate::ipc::socket_path()
        .and_then(UnixStream::connect)
        .and_then(|mut s| s.write_all(b"reload\n"))
        .is_ok()
}

/// Просит службу показать «Об этом компьютере». `false` — службы нет.
pub fn ask_daemon_about() -> bool {
    crate::ipc::socket_path()
        .and_then(UnixStream::connect)
        .and_then(|mut s| s.write_all(b"about\n"))
        .is_ok()
}

/// Служба уже запущена (кто-то слушает её сокет)?
pub fn daemon_running() -> bool {
    crate::ipc::socket_path()
        .and_then(UnixStream::connect)
        .is_ok()
}

/// Просит запущенную службу открыть окно. `false` — службы нет.
pub fn ask_daemon(panel: Panel) -> bool {
    crate::ipc::socket_path()
        .and_then(UnixStream::connect)
        .and_then(|mut s| s.write_all(format!("{}\n", panel.name()).as_bytes()))
        .is_ok()
}

fn grid(config: &Config) -> Grid {
    Grid {
        columns: config.apps_columns,
        rows: config.apps_rows,
        icon: config.apps_icon,
    }
}

/// Настройки чтения ярлыков: папки из окружения, скрытие и названия — из конфига.
pub fn app_settings(config: &Config) -> Settings {
    Settings {
        hide: config.hide_apps.clone(),
        rename: config.rename_apps.clone(),
        ..Settings::from_env()
    }
}

/// Масштаб для крупных экранов — до создания окон: из настроек, при «auto» —
/// по DPI системы. `MIMSHEL_SCALE` — задать для проверки, не трогая настройки.
pub(crate) fn set_scale(config: &Config) {
    mimshel_core::theme::apply(config);
    let forced = mimshel_core::names::env("SCALE")
        .and_then(|v| v.into_string().ok())
        .and_then(|v| v.replace(',', ".").parse::<f32>().ok());
    let k = forced
        .or(config.scale)
        .unwrap_or_else(crate::platform::system_scale);
    mimshel_render::set_scale(k);
    if mimshel_render::scale() != 1.0 {
        eprintln!("Масштаб: {}", mimshel_render::scale());
    }
}

/// Запускает окна. `once` — открыть это окно один раз и выйти после закрытия;
/// `None` — работать службой и ждать команд.
pub fn run(once: Option<Panel>) -> Result<()> {
    let start = Instant::now();
    // Время шагов запуска — в журнал: долгий запуск после загрузки ВМ иначе
    // не разобрать.
    let mut steps: Vec<(&str, std::time::Duration)> = Vec::new();
    let mut last = start;
    let mut step = |name: &'static str| {
        let now = Instant::now();
        steps.push((name, now - last));
        last = now;
    };
    let daemon = once.is_none();
    let config = load_config();
    set_scale(&config);
    step("настройки");
    // Шрифты читаются с диска долго (после загрузки системы — секунды): пусть
    // грузятся заодно со списком программ и значками. Службе для первого показа
    // хватает основного семейства, полный набор она подгрузит после.
    let fonts = {
        let family = config.font.clone();
        std::thread::spawn(move || {
            daemon
                .then(|| Fonts::quick(&family))
                .flatten()
                .unwrap_or_else(|| Fonts::new(&family))
        })
    };
    let (tx, rx) = mpsc::channel();
    crate::transfer_job::connect(tx.clone());

    // When the config file was last read (see the hot reload watcher).
    let config_seen = Arc::new(Mutex::new(None));
    if daemon {
        listen(tx.clone())?;
        // Hot reload watcher (v2): if the config file is edited by hand
        // (not via `mimshel set`, which also sends `reload` over the
        // socket), the daemon picks it up within ~2 s without exiting.
        // Reload itself only reads the file, so it cannot retrigger. A
        // reload asked for over the socket records the file's time too, so
        // the watcher does not read the same change a second time.
        {
            let watch_tx = tx.clone();
            let seen = Arc::clone(&config_seen);
            std::thread::spawn(move || {
                *seen.lock().unwrap_or_else(|p| p.into_inner()) = config_mtime();
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(2));
                    let now = config_mtime();
                    let mut last = seen.lock().unwrap_or_else(|p| p.into_inner());
                    if now != *last {
                        *last = now;
                        drop(last);
                        if watch_tx.send(Msg::Reload).is_err() {
                            break;
                        }
                    }
                }
            });
        }
        // У виртуальной клавиатуры после входа одна раскладка (урок 18): одно
        // нажатие от программы — и значок раскладки пропадал. Вернуть все;
        // строка меню сама заметит смену клавиатуры.
        std::thread::spawn(|| {
            if mimshel_setup::parts::fix_virtual_keyboard() {
                eprintln!("Раскладки виртуальной клавиатуры восстановлены");
            }
        });
    }
    let platform = Arc::new(Display::connect()?);
    step("экран");
    // What this screen cannot do yet (the Wayland side while it is being
    // built): said once, so that a part doing nothing there is no riddle.
    let lacks: Vec<crate::platform::Capability> = crate::platform::Capability::ALL
        .into_iter()
        .filter(|what| !platform.can(*what))
        .collect();
    if !lacks.is_empty() {
        eprintln!("Этот экран пока не умеет: {lacks:?}");
    }
    {
        let platform = platform.clone();
        let tx = tx.clone();
        std::thread::spawn(move || {
            loop {
                match platform.next_event() {
                    Ok(ev) => {
                        if tx.send(Msg::X(ev)).is_err() {
                            break;
                        }
                    }
                    // The screen is gone (the session ended, the server
                    // died): leave now. The main loop would only find out
                    // at its next request — up to a minute later, with the
                    // clock.
                    Err(e) => {
                        eprintln!("Связь с экраном потеряна: {e}");
                        std::process::exit(1);
                    }
                }
            }
        });
    }

    // Рабочий стол — первым: обои рисуются в фоне, пока грузится остальное.
    let desktop = if daemon && config.desktop {
        Some(DesktopUi::new(&platform, &config, tx.clone())?)
    } else {
        None
    };
    step("рабочий стол");
    let folders = if daemon && config.folders {
        crate::folder_ui::automount(tx.clone());
        Some(FolderUi::new(&platform, &config, tx.clone())?)
    } else {
        None
    };

    let settings = Arc::new(Mutex::new(app_settings(&config)));
    let all_apps = mimshel_apps::load_all(&settings.lock().unwrap_or_else(|p| p.into_inner()));
    let apps = visible(&all_apps);
    step("программы");
    let mut icons = Icons::new(&config.icon_theme);
    if daemon {
        watch_apps(Arc::clone(&settings), tx.clone());
    }
    // Своя строка меню — только у службы и только если выбрана вместо панели
    // Xfce (`MIMSHEL_MENUBAR=1` — включить для проверки, не трогая настройки).
    let config_io = crate::config_io::Queue::new(config_path().map(config_store), tx.clone());
    let menubar = if daemon && (config.menubar || mimshel_core::names::flag("MENUBAR")) {
        Some(MenubarUi::new(
            &platform,
            &config,
            all_apps.clone(),
            tx.clone(),
            config_io.clone(),
        )?)
    } else {
        None
    };
    let level_osd = if menubar.is_some() {
        crate::status::watch_backlight(tx.clone());
        Some(LevelOsd::new(&platform, config.language)?)
    } else {
        None
    };
    step("строка меню");
    // Свои уведомления — вместо xfce4-notifyd (`MIMSHEL_NOTIFY=1` — для проверки).
    let mut notify = if daemon && (config.notify || mimshel_core::names::flag("NOTIFY")) {
        if menubar.is_none() {
            crate::status::watch_dnd(tx.clone());
        }
        Some(NotifyUi::new(
            &platform,
            all_apps.clone(),
            config.menubar_height,
            true,
            tx.clone(),
        )?)
    } else {
        None
    };
    if let Some(n) = &mut notify {
        n.set_language(config.language);
    }
    step("уведомления");
    if daemon {
        // Up after a crash — tell the user through our own banners, or
        // through notify-send when notifications belong to Xfce (once;
        // last-crash is removed when read).
        crate::crash::announce_restart(notify.as_mut(), &mut icons, config.language);
    }
    // Свой док — только у службы и только если он выбран вместо Plank.
    let dock = if daemon && config.dock {
        let progress = tx.clone();
        mimshel_dbus::progress::watch(move |id, value| {
            progress.send(Msg::Progress(id, value)).is_ok()
        });
        let dock = DockUi::new(&platform, &config, all_apps, tx.clone(), config_io.clone())?;
        dock.preload(&mut icons);
        Some(dock)
    } else {
        None
    };
    step("док");
    let preload: Vec<String> = apps.iter().filter_map(|a| a.icon.clone()).collect();
    let fonts = fonts.join().map_err(|_| "сбой при загрузке шрифтов")?;
    step("шрифты");
    let (sw, sh) = platform.screen_size();
    if daemon && platform.can(crate::platform::Capability::Trackpad) {
        if let Err(e) = platform.watch_trackpad(&config.trackpad) {
            eprintln!("Trackpad: {e}");
        }
        std::thread::spawn(mimshel_setup::trackpad::restore_scroll);
    }
    let mut ui = Ui {
        trackpad: config.trackpad.clone(),
        overview: Overview::default(),
        overview_popup: platform.create_popup("overview")?,
        language: config.language,
        video: daemon.then(crate::video_pause::Controller::default),
        pause_video: config.pause_video,
        covered: false,
        platform: &platform,
        fonts,
        icons,
        search_popup: platform.create_popup("search")?,
        apps_popup: platform.create_popup("apps")?,
        search: SearchPanel::new(apps.clone()),
        apps_panel: AppsPanel::new(apps, (u32::from(sw), u32::from(sh)), grid(&config)),
        background: None,
        frame: None,
        shown: None,
        terminal: terminal_command(&config),
        dock,
        desktop,
        folders,
        menubar,
        level_osd,
        notify,
        about: crate::about_ui::AboutUi::new(config.language),
        transfers: crate::transfer_ui::TransferUi::new(config.language),
        tx: tx.clone(),
        app_settings: settings,
        config_seen,
        config_io,
    };
    ui.update_video(true);
    ui.search.set_language(config.language);
    ui.apps_panel.set_language(config.language);
    ui.flush()?;
    step("окна");
    if daemon {
        // Иконки всех программ — заранее, чтобы первое открытие «Поиска» и
        // «Программ» было мгновенным. Уже после показа строки меню и дока:
        // им эти иконки не нужны.
        for name in &preload {
            ui.icons.get(name, ROW_ICON);
            ui.icons.get(name, config.apps_icon);
        }
        if let Some(folders) = &ui.folders {
            folders.preload(&mut ui.icons);
        }
        step("значки");
        // Полный набор шрифтов (значки ●, ✓, другие языки в уведомлениях) —
        // в фоне; готов — заменит быстрый.
        let family = config.font.clone();
        let tx = tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Fonts(Box::new(Fonts::new(&family))));
        });
    }
    match once {
        None => {
            eprintln!("Служба готова за {:?}", start.elapsed());
            let line: Vec<String> = steps
                .iter()
                .map(|(name, d)| format!("{name} {:.2} с", d.as_secs_f32()))
                .collect();
            eprintln!("  по шагам: {}", line.join(", "));
        }
        Some(panel) => {
            ui.toggle(panel)?;
            eprintln!("Окно открыто за {:?}", start.elapsed());
        }
    }

    let timing = mimshel_core::names::flag("TIMING");
    // Медленный шаг основного потока — в журнал (с SHELL_TIMING): пока он
    // идёт, всё остальное ждёт.
    let slow = |what: &str, t: Instant| {
        if timing && t.elapsed() > std::time::Duration::from_millis(30) {
            eprintln!("Медленно: {what} — {:?}", t.elapsed());
        }
    };
    loop {
        let deadline = ui
            .level_osd
            .as_ref()
            .and_then(LevelOsd::deadline)
            .into_iter()
            .chain(ui.dock.as_ref().and_then(DockUi::deadline))
            .chain(ui.desktop.as_ref().and_then(DesktopUi::deadline))
            .chain(ui.notify.as_ref().and_then(|notify| notify.deadline()))
            .min();
        let msg = if let Some(deadline) = deadline {
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(msg) => msg,
                Err(mpsc::RecvTimeoutError::Timeout) => Msg::Tick,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            let Ok(msg) = rx.recv() else { break };
            msg
        };
        let t = Instant::now();
        let what = if timing { msg.name() } else { String::new() };
        ui.message(msg)?;
        slow(&what, t);
        // Всё, что накопилось, пока шёл прошлый кадр, — разом, а док
        // рисуем один раз по итогу. Иначе при быстром движении мыши кадры
        // отстают от событий и док ещё секунды «доигрывает» старые движения.
        for msg in rx.try_iter().take(256) {
            let t = Instant::now();
            let what = if timing { msg.name() } else { String::new() };
            ui.message(msg)?;
            slow(&what, t);
        }
        let t = Instant::now();
        ui.flush()?;
        slow("перерисовка", t);
        if !daemon && ui.shown.is_none() {
            break;
        }
    }
    Ok(())
}

struct Ui<'a> {
    trackpad: Trackpad,
    overview: Overview,
    overview_popup: Popup,
    language: mimshel_core::i18n::Language,
    video: Option<crate::video_pause::Controller>,
    pause_video: bool,
    covered: bool,
    platform: &'a Display,
    fonts: Fonts,
    icons: Icons,
    search_popup: Popup,
    apps_popup: Popup,
    search: SearchPanel,
    apps_panel: AppsPanel,
    /// Размытый снимок стола под окном «Программы» — делается при каждом открытии.
    background: Option<Pixmap>,
    /// Последняя нарисованная картинка — чтобы быстро повторить её по Expose.
    frame: Option<Canvas>,
    shown: Option<Panel>,
    terminal: Vec<String>,
    dock: Option<DockUi>,
    desktop: Option<DesktopUi>,
    folders: Option<FolderUi>,
    menubar: Option<MenubarUi>,
    level_osd: Option<LevelOsd>,
    notify: Option<NotifyUi>,
    about: crate::about_ui::AboutUi,
    transfers: crate::transfer_ui::TransferUi,
    /// Для потоков, которые служба запускает сама (сведения «Об этом компьютере»).
    tx: Sender<Msg>,
    /// How app shortcuts are read (`[apps] hide` and `rename`), shared with
    /// the thread that re-reads them when they change (`watch_apps`).
    app_settings: Arc<Mutex<Settings>>,
    /// The config file's time when it was last read.
    config_seen: Arc<Mutex<Option<std::time::SystemTime>>>,
    config_io: crate::config_io::Queue,
}

impl Ui<'_> {
    fn gesture(&mut self, g: Gesture, window: u32) -> Result<()> {
        if !self.platform.gesture_current(window) {
            return Ok(());
        }
        let app = if g.fingers() > 2 && window != 0 && !self.trackpad.rules.is_empty() {
            self.platform.swipe_app(window)
        } else {
            None
        };
        let action = self.trackpad.action_for(g, app.as_deref());
        if !self.trackpad.enabled
            || action == PadAction::Off
            || mimshel_setup::lock::screen_locked()
        {
            return Ok(());
        }
        match action {
            PadAction::Apps => self.toggle(Panel::Apps),
            PadAction::Search => self.toggle(Panel::Search),
            PadAction::Overview => self.toggle(Panel::Overview),
            PadAction::Off => Ok(()),
            PadAction::Desktop => {
                let restore_if_shown = self.shown.is_none();
                self.hide()?;
                self.platform.show_desktop(restore_if_shown)
            }
            PadAction::Previous | PadAction::Next => {
                if let Some((current, count)) = self.platform.workspaces() {
                    let target = if action == PadAction::Next {
                        current + 1
                    } else {
                        current.saturating_sub(1)
                    };
                    if target < count && target != current {
                        self.hide()?;
                        self.platform.switch_workspace(target)?;
                    }
                }
                Ok(())
            }
            PadAction::ZoomIn | PadAction::ZoomOut => {
                if self.shown.is_none() {
                    self.platform.zoom_at_pointer(action == PadAction::ZoomIn)?;
                }
                Ok(())
            }
        }
    }

    fn toggle(&mut self, panel: Panel) -> Result<()> {
        if panel == Panel::Overview && mimshel_setup::lock::screen_locked() {
            return Ok(());
        }
        if let Some(dock) = &mut self.dock {
            dock.close_popups(self.platform)?;
        }
        if let Some(desktop) = &mut self.desktop {
            desktop.close_popups(self.platform)?;
        }
        if let Some(folders) = &mut self.folders {
            folders.close_popups(self.platform)?;
        }
        if let Some(menubar) = &mut self.menubar {
            menubar.close_popup(self.platform)?;
        }
        if let Some(notify) = &mut self.notify {
            notify.close_center(self.platform)?;
        }
        let was = self.shown;
        if was.is_some() {
            self.hide()?;
        }
        if was == Some(panel) {
            return Ok(());
        }
        if was.is_some() && panel == Panel::Apps {
            // Переход из «Поиска»: композитор должен успеть убрать его с экрана,
            // иначе он попадёт в снимок под размытый фон.
            self.platform.sync()?;
            std::thread::sleep(SETTLE);
        }
        // An open launcher holds the keyboard. Use the same shortcuts as
        // the desktop for closing it and switching to the other launcher.
        use mimshel_setup::{paths, shortcuts::preferred};
        self.search
            .set_shortcut(&preferred(paths::SEARCH_SHORTCUT.keys));
        self.apps_panel
            .set_shortcut(&preferred(paths::APPS_SHORTCUT.keys));
        match panel {
            Panel::Search => self.show_search(),
            Panel::Apps => self.show_apps(),
            Panel::Overview => {
                self.overview = Overview::open(self.platform);
                let frame = self
                    .overview
                    .render(self.platform, &mut self.fonts, self.language)?;
                self.overview_popup.show_fullscreen(self.platform)?;
                self.overview_popup.present(self.platform, &frame)?;
                self.frame = Some(frame);
                self.shown = Some(Panel::Overview);
                Ok(())
            }
        }
    }

    fn show_search(&mut self) -> Result<()> {
        self.search.reset();
        let frame = self.search.render(&mut self.fonts, &mut self.icons);
        let (x, y) = self.search_position(frame.width());
        let (w, h) = (frame.width() as u16, frame.height() as u16);
        self.search_popup.show(self.platform, x, y, w, h)?;
        self.search_popup.present(self.platform, &frame)?;
        self.frame = Some(frame);
        self.shown = Some(Panel::Search);
        Ok(())
    }

    fn show_apps(&mut self) -> Result<()> {
        let start = Instant::now();
        let (w, h) = self.platform.screen_size();
        self.apps_panel.set_screen(u32::from(w), u32::from(h));
        self.apps_panel.reset();
        // Снимок — до показа окна, иначе в него попадёт само окно.
        let shot = match self.platform.capture_screen() {
            Ok(shot) => Some(shot),
            Err(e) => {
                eprintln!("Снимок экрана не получился, фон будет ровным: {e}");
                None
            }
        };
        let shot_time = start.elapsed();
        // Фон — в пикселях экрана, всё остальное окно считает в точках.
        let (pw, ph) = self.platform.screen_pixels();
        let background = backdrop(shot.as_ref(), (u32::from(pw), u32::from(ph)));
        let blur_time = start.elapsed();
        let scale = self.platform.scale();
        let frame = self
            .apps_panel
            .render(&background, scale, &mut self.fonts, &mut self.icons);
        let render_time = start.elapsed();
        self.apps_popup.show_fullscreen(self.platform)?;
        self.apps_popup.present(self.platform, &frame)?;
        eprintln!(
            "Программы: снимок {shot_time:?}, размытие {:?}, рисование {:?}, вывод {:?}",
            blur_time - shot_time,
            render_time - blur_time,
            start.elapsed() - render_time
        );
        self.background = Some(background);
        self.frame = Some(frame);
        self.shown = Some(Panel::Apps);
        Ok(())
    }

    fn hide(&mut self) -> Result<()> {
        match self.shown {
            Some(Panel::Search) => self.search_popup.hide(self.platform)?,
            Some(Panel::Apps) => self.apps_popup.hide(self.platform)?,
            Some(Panel::Overview) => {
                self.overview_popup.hide(self.platform)?;
                self.overview = Overview::default();
            }
            None => {}
        }
        self.shown = None;
        self.frame = None;
        // Снимок стола занимает ~15 МБ — незачем держать его закрытым.
        self.background = None;
        Ok(())
    }

    /// Левый верхний угол «Поиска»: по центру, на 22 % высоты экрана.
    /// Centred on the primary monitor.
    fn search_position(&self, width: u32) -> (i16, i16) {
        let (ax, ay, aw, ah) = self.platform.primary_area();
        let x = ax + (aw as i32 - width as i32) / 2;
        let y = ay + (ah as f32 * TOP) as i32;
        (x as i16, y as i16)
    }

    fn redraw(&mut self) -> Result<()> {
        match self.shown {
            Some(Panel::Overview) => {
                let frame = self
                    .overview
                    .render(self.platform, &mut self.fonts, self.language)?;
                self.overview_popup.present(self.platform, &frame)?;
                self.frame = Some(frame);
            }
            Some(Panel::Search) => {
                let frame = self.search.render(&mut self.fonts, &mut self.icons);
                let old = self.frame.as_ref().map(|f| (f.width(), f.height()));
                if old != Some((frame.width(), frame.height())) {
                    let (x, y) = self.search_position(frame.width());
                    let (w, h) = (frame.width() as u16, frame.height() as u16);
                    self.search_popup.set_geometry(self.platform, x, y, w, h)?;
                }
                self.search_popup.present(self.platform, &frame)?;
                self.frame = Some(frame);
            }
            Some(Panel::Apps) => {
                let Some(background) = &self.background else {
                    return Ok(());
                };
                let scale = self.platform.scale();
                let frame =
                    self.apps_panel
                        .render(background, scale, &mut self.fonts, &mut self.icons);
                self.apps_popup.present(self.platform, &frame)?;
                self.frame = Some(frame);
            }
            None => {}
        }
        Ok(())
    }

    /// Перерисовать строку меню и док, если в них что-то изменилось.
    fn flush(&mut self) -> Result<()> {
        if let Some(osd) = &mut self.level_osd {
            osd.expire(self.platform)?;
        }
        let timing = mimshel_core::names::flag("TIMING");
        let t = Instant::now();
        self.transfers
            .flush(self.platform, &mut self.fonts, &mut self.icons)?;
        self.about
            .flush(self.platform, &mut self.fonts, &mut self.icons)?;
        // Окна папок — первыми: их ждут (только что открыли папку).
        if let Some(folders) = &mut self.folders {
            folders.flush(self.platform, &mut self.fonts, &mut self.icons)?;
        }
        let folders_time = t.elapsed();
        if let Some(menubar) = &mut self.menubar {
            menubar.flush(self.platform, &mut self.fonts, &mut self.icons)?;
        }
        if let Some(notify) = &mut self.notify {
            notify.flush(self.platform, &mut self.fonts)?;
            // Колокольчик в строке меню подсвечен, пока открыт центр уведомлений.
            if let Some(menubar) = &mut self.menubar {
                menubar.set_center_open(notify.center_open());
            }
        }
        let bar_time = t.elapsed();
        if let Some(dock) = &mut self.dock {
            dock.flush(self.platform, &mut self.fonts, &mut self.icons)?;
        }
        let dock_time = t.elapsed();
        if let Some(video) = &mut self.video {
            video.update(
                self.covered
                    || self
                        .desktop
                        .as_ref()
                        .is_some_and(DesktopUi::suppress_external),
            );
        }
        if let Some(desktop) = &mut self.desktop {
            desktop.flush(
                self.platform,
                &mut self.fonts,
                &mut self.icons,
                matches!(self.shown, Some(Panel::Apps | Panel::Overview)),
            )?;
        }
        if timing && t.elapsed() > std::time::Duration::from_millis(30) {
            eprintln!(
                "  перерисовка: окна папок {folders_time:?}, строка меню и уведомления {:?}, \
                 док {:?}, стол {:?}",
                bar_time - folders_time,
                dock_time - bar_time,
                t.elapsed() - dock_time
            );
        }
        Ok(())
    }

    /// Hot reload (v2): re-read config, switch language (and wallpaper)
    /// in every daemon component, and mark them dirty. The main loop
    /// calls `flush()` right after this message, so the bar, dock,
    /// desktop, folder windows and next-opened popups redraw in the
    /// new language without the daemon exiting (PID unchanged).
    /// Already-open terminal windows and already-open popups keep
    /// their old wording until reopened (see docs/i18n.md).
    fn reload(&mut self, config: Config) -> Result<()> {
        mimshel_core::theme::apply(&config);
        self.language = config.language;
        if self.trackpad != config.trackpad {
            if let Err(e) = self.platform.watch_trackpad(&config.trackpad) {
                eprintln!("Trackpad: {e}");
            }
            self.trackpad = config.trackpad.clone();
        }
        self.pause_video = config.pause_video;
        self.update_video(true);
        let lang = config.language;
        eprintln!("Reloaded language: {}", lang.name());
        if let Some(osd) = &mut self.level_osd {
            osd.language = lang;
        }
        self.search.set_language(lang);
        self.apps_panel.set_language(lang);
        if let Some(dock) = &mut self.dock {
            dock.set_language(lang);
            dock.sync_config(self.platform, &config)?;
        }
        if let Some(menubar) = &mut self.menubar {
            menubar.set_language(lang);
            menubar.set_hidden_ids(config.menubar_hidden.clone());
        }
        if let Some(notify) = &mut self.notify {
            notify.set_language(lang);
        }
        if let Some(desktop) = &mut self.desktop {
            desktop.set_config(self.platform, &config);
        }
        if let Some(folders) = &mut self.folders {
            folders.reload(self.platform, &config)?;
        }
        self.about.set_language(lang);
        self.transfers.set_language(lang);
        self.terminal = terminal_command(&config);
        // The program names we give (`[apps] rename`: «Проводник», "File
        // Manager") follow the language; the list is read again off the main
        // thread and comes back as `Msg::Apps`.
        let new = app_settings(&config);
        let changed = {
            let mut current = self.app_settings.lock().unwrap_or_else(|p| p.into_inner());
            let changed = current.rename != new.rename || current.hide != new.hide;
            if changed {
                *current = new.clone();
            }
            changed
        };
        if changed {
            let tx = self.tx.clone();
            std::thread::spawn(move || {
                let _ = tx.send(Msg::Apps(mimshel_apps::load_all(&new)));
            });
        }
        if self.shown.is_some() {
            self.redraw()?;
        }
        Ok(())
    }

    fn set_apps(&mut self, all: Vec<App>) -> Result<()> {
        // Новые программы могли принести свои значки.
        self.icons.refresh();
        let apps = visible(&all);
        self.search.set_apps(apps.clone());
        self.apps_panel.set_apps(apps);
        if let Some(menubar) = &mut self.menubar {
            menubar.set_apps(self.platform, all.clone());
        }
        if let Some(notify) = &mut self.notify {
            notify.set_apps(all.clone());
        }
        if let Some(dock) = &mut self.dock {
            dock.set_apps(self.platform, all)?;
        }
        if self.shown.is_some() {
            self.redraw()?;
        }
        Ok(())
    }

    fn message(&mut self, msg: Msg) -> Result<()> {
        match msg {
            Msg::WallpaperDecoder(mut stream) => {
                if let Some(name) = self.desktop.as_ref().and_then(|d| d.active_decoder()) {
                    // The client socket is nonblocking and the reply is at most 5 bytes.
                    let _ = stream.write_all(name.as_bytes());
                }
                Ok(())
            }
            Msg::Reload => {
                *self.config_seen.lock().unwrap_or_else(|p| p.into_inner()) = config_mtime();
                self.config_io.submit(crate::config_io::Change::Reload);
                Ok(())
            }
            Msg::ConfigLoaded(id, config) => {
                if self.config_io.current(id) {
                    self.reload(*config)
                } else {
                    Ok(())
                }
            }
            Msg::Toggle(panel) => self.toggle(panel),
            Msg::Apps(apps) => self.set_apps(apps),
            Msg::Fonts(fonts) => {
                self.fonts = *fonts;
                // Новый набор шрифтов ещё не рисовал букв окна папки —
                // нарисовать его один раз невидимо, чтобы первое окно
                // открылось без задержки.
                if let Some(folders) = &self.folders {
                    folders.warm_up(&mut self.fonts, &mut self.icons);
                }
                Ok(())
            }
            Msg::Desktop(msg) => match &mut self.desktop {
                Some(desktop) => desktop.message(self.platform, *msg),
                None => Ok(()),
            },
            // Список файлов пришёл — нарисовать окно сразу, не дожидаясь,
            // пока док и строка меню разберут появление нового окна.
            Msg::Folder(msg) => match &mut self.folders {
                Some(folders) => {
                    folders.message(self.platform, &mut self.fonts, *msg)?;
                    folders.flush(self.platform, &mut self.fonts, &mut self.icons)
                }
                None => Ok(()),
            },
            Msg::ShowAbout => {
                crate::about_ui::AboutUi::request(self.tx.clone());
                Ok(())
            }
            Msg::About(info) => self.about.show(self.platform, *info),
            Msg::TransferStarted(handle) => {
                self.transfers.started(handle);
                self.transfers.tick(self.platform)
            }
            Msg::TransferTick => {
                self.transfers.tick(self.platform)?;
                if let Some(dock) = &mut self.dock {
                    dock.set_progress("mimshel-folder.desktop".into(), self.transfers.percent());
                }
                Ok(())
            }
            Msg::Progress(id, value) => {
                if let Some(dock) = &mut self.dock {
                    dock.set_progress(id, value)
                }
                Ok(())
            }
            Msg::OpenFolder(path) => match &mut self.folders {
                Some(folders) => folders.open(self.platform, path),
                // Свой Проводник выключен — прежний (Thunar).
                None => {
                    crate::folder_ui::open_elsewhere(&path);
                    Ok(())
                }
            },
            Msg::DropFinished { ticket, success } => {
                self.platform.finish_drop(ticket, success);
                Ok(())
            }
            Msg::X(ev) => {
                if mimshel_core::names::flag("DEBUG_DOCK") {
                    eprintln!("X: {ev:?}");
                }
                self.event(ev)
            }
            Msg::Tick => {
                if let Some(notify) = &mut self.notify {
                    notify.tick();
                }
                Ok(())
            }
            Msg::Notify(e) => {
                if let Some(notify) = &mut self.notify {
                    if let Some(osd) = &mut self.level_osd
                        && let Some(value) = notify.take_brightness(&e)
                    {
                        osd.backlight(self.platform, &mut self.fonts, Some(value), true)?;
                    } else {
                        notify.notify_event(&mut self.icons, e);
                    }
                }
                Ok(())
            }
            Msg::ToggleCenter => match &mut self.notify {
                Some(notify) => notify.toggle_center(self.platform, &mut self.fonts),
                None => Ok(()),
            },
            Msg::Trash(full) => {
                if let Some(dock) = &mut self.dock {
                    dock.set_trash(self.platform, full)?;
                }
                Ok(())
            }
            Msg::Clock(text, today) => {
                if let Some(menubar) = &mut self.menubar {
                    menubar.set_clock(text, today);
                }
                Ok(())
            }
            Msg::Backlight(value) => {
                if let Some(osd) = &mut self.level_osd {
                    osd.backlight(self.platform, &mut self.fonts, value, false)?;
                }
                Ok(())
            }
            Msg::Sound(sound) => {
                if let Some(osd) = &mut self.level_osd {
                    osd.sound(
                        self.platform,
                        &mut self.fonts,
                        sound.as_ref().map(|s| (s.volume, s.muted)),
                    )?;
                }
                if let Some(menubar) = &mut self.menubar {
                    menubar.set_sound(sound);
                }
                Ok(())
            }
            Msg::Control(network, bluetooth) => {
                if let Some(menubar) = &mut self.menubar {
                    menubar.set_control(network, bluetooth);
                }
                Ok(())
            }
            Msg::Battery(battery) => {
                if let Some(menubar) = &mut self.menubar {
                    menubar.set_battery(battery);
                }
                Ok(())
            }
            Msg::Dnd(on) => {
                if let Some(menubar) = &mut self.menubar {
                    menubar.set_dnd(on);
                }
                if let Some(notify) = &mut self.notify {
                    notify.set_dnd(on);
                }
                Ok(())
            }
            Msg::AppMenu(update) => match &mut self.menubar {
                Some(menubar) => menubar.app_menu_update(self.platform, &mut self.fonts, update),
                None => Ok(()),
            },
            Msg::Tray(update) => match &mut self.menubar {
                Some(menubar) => {
                    menubar.tray_update(self.platform, &mut self.fonts, &mut self.icons, update)
                }
                None => Ok(()),
            },
            Msg::Net(state) => {
                if let Some(menubar) = &mut self.menubar {
                    menubar.set_net_state(state);
                }
                Ok(())
            }
            Msg::NetDone(ssid, error) => {
                if let Some(menubar) = &mut self.menubar {
                    menubar.net_done(&ssid, error);
                }
                Ok(())
            }
            Msg::Bluetooth(state) => {
                if let Some(menubar) = &mut self.menubar {
                    menubar.set_bluetooth_state(state);
                }
                Ok(())
            }
        }
    }

    fn update_video(&mut self, subscribe: bool) {
        self.covered = self.pause_video
            && self
                .platform
                .wallpaper_covered(subscribe && self.dock.is_none());
        if let Some(desktop) = &mut self.desktop {
            desktop.set_covered(self.covered);
        }
    }

    fn event(&mut self, ev: Event) -> Result<()> {
        use crate::platform::Property;
        if ev == Event::InputDeviceAdded {
            std::thread::spawn(mimshel_setup::trackpad::restore_scroll);
            return Ok(());
        }
        if let Event::Gesture(g, window) = ev {
            if let Err(e) = self.gesture(g, window) {
                eprintln!("Gesture: {e}");
            }
            return Ok(());
        }
        if self.shown == Some(Panel::Overview) {
            if let Event::Configure { window, .. } = ev
                && self.platform.is_screen(window)
            {
                self.hide()?;
            }
            match self.overview.event(ev) {
                Response::Close => return self.hide(),
                Response::Redraw => return self.redraw(),
                Response::Activate(window) => {
                    self.hide()?;
                    return self.platform.activate(window);
                }
                Response::Ignore
                    if matches!(
                        ev,
                        Event::Key(_)
                            | Event::Motion { .. }
                            | Event::Button { .. }
                            | Event::Release { .. }
                    ) =>
                {
                    return Ok(());
                }
                Response::Ignore => {}
            }
        }
        if matches!(
            ev,
            Event::Property {
                what: Property::ActiveWindow | Property::State,
                ..
            }
        ) {
            self.update_video(matches!(
                ev,
                Event::Property {
                    what: Property::ActiveWindow,
                    ..
                }
            ));
        }
        if let Event::Expose { window } = ev
            && let Some(osd) = &self.level_osd
            && osd.owns(window)
        {
            return osd.repaint(self.platform);
        }
        // Открыто окно «Поиск» или «Программы» — клавиатура его (оно её и
        // захватило). Иначе нажатия забирали стол или окно папки, если они
        // были активны, и в поиске ничего не набиралось.
        let to_panel = matches!(ev, Event::Key(_)) && self.shown.is_some();
        // A key grabbed by a dock menu or drag must not reach a focused
        // folder (e.g. Enter or Escape while renaming a file).
        if matches!(ev, Event::Key(_))
            && !to_panel
            && let Some(dock) = &mut self.dock
            && dock.wants(self.platform, &ev)
        {
            return dock.event(self.platform, &mut self.fonts, ev);
        }
        // Щелчок по своему же окну (стол, док, окно папки, уведомление)
        // приходит прямо ему, мимо захвата мыши всплывающим окном. Открытое
        // окошко строки меню и центр уведомлений закрываются, как при щелчке
        // по окну другой программы.
        if let Event::Button { window, .. } = ev {
            let on_menubar = self.menubar.as_ref().is_some_and(|m| m.owns(window));
            let on_notify = self.notify.as_ref().is_some_and(|n| n.owns(window));
            if let Some(menubar) = &mut self.menubar
                && menubar.popup_open()
                && !on_menubar
            {
                menubar.close_popup(self.platform)?;
            }
            // Щелчок по строке меню центр не закрывает: колокольчик сам его
            // открывает и закрывает.
            if let Some(notify) = &mut self.notify
                && notify.center_open()
                && !on_notify
                && !on_menubar
            {
                notify.close_center(self.platform)?;
            }
        }
        // Одно событие может быть нужно и строке меню, и доку (например,
        // сменилось активное окно).
        let mut handled = false;
        if let Some(notify) = &mut self.notify
            && !to_panel
            && notify.wants(&ev)
        {
            return notify.event(self.platform, &mut self.fonts, ev);
        }
        if let Some(menubar) = &mut self.menubar
            && !to_panel
            && menubar.wants(self.platform, &ev)
        {
            menubar.event(self.platform, &mut self.fonts, ev)?;
            handled = true;
        }
        if let Some(dock) = &mut self.dock
            && !to_panel
            && dock.wants(self.platform, &ev)
        {
            dock.event(self.platform, &mut self.fonts, ev)?;
            handled = true;
        }
        if let Some(desktop) = &mut self.desktop
            && !to_panel
            && desktop.wants(self.platform, &ev)
        {
            desktop.event(self.platform, &mut self.fonts, ev)?;
            handled = true;
        }
        if !to_panel && self.transfers.wants(self.platform, &ev) {
            return self.transfers.event(self.platform, ev);
        }
        if !to_panel && self.about.wants(self.platform, &ev) {
            return self.about.event(self.platform, ev);
        }
        if let Some(folders) = &mut self.folders
            && !to_panel
            && folders.wants(self.platform, &ev)
        {
            folders.event(self.platform, &mut self.fonts, ev)?;
            handled = true;
        }
        if handled {
            return Ok(());
        }
        let Some(panel) = self.shown else {
            return Ok(());
        };
        if let Event::Key(k) = ev {
            if panel == Panel::Search && self.apps_panel.is_shortcut(k) {
                return self.toggle(Panel::Apps);
            }
            if panel == Panel::Apps && self.search.is_shortcut(k) {
                return self.toggle(Panel::Search);
            }
        }
        let action = match (panel, ev) {
            (Panel::Search, Event::Key(k)) => self.search.key(k),
            (Panel::Apps, Event::Key(k)) => self.apps_panel.key(k),
            (Panel::Search, Event::Button { x, y, button, .. }) => {
                self.search.click(i32::from(x), i32::from(y), button)
            }
            (Panel::Apps, Event::Button { x, y, button, .. }) => {
                self.apps_panel.click(i32::from(x), i32::from(y), button)
            }
            (Panel::Search, Event::Motion { x, y, .. }) => {
                self.search.motion(i32::from(x), i32::from(y))
            }
            (_, Event::Expose { .. }) => {
                if let Some(frame) = &self.frame {
                    let popup = match panel {
                        Panel::Search => &self.search_popup,
                        Panel::Apps => &self.apps_popup,
                        Panel::Overview => &self.overview_popup,
                    };
                    popup.present(self.platform, frame)?;
                }
                Action::Nothing
            }
            _ => Action::Nothing,
        };
        match action {
            Action::Nothing => {}
            Action::Redraw => self.redraw()?,
            Action::Close => self.hide()?,
            Action::Launch(app) => {
                self.hide()?;
                match launch_app(&app, &self.terminal) {
                    Ok(_) => {
                        if let Some(dock) = &mut self.dock {
                            dock.launched(&app);
                        }
                    }
                    Err(e) => eprintln!("Не удалось запустить «{}»: {e}", app.name),
                }
            }
        }
        Ok(())
    }
}

/// Принимает команды через сокет в отдельном потоке.
fn listen(tx: Sender<Msg>) -> Result<()> {
    let path = crate::ipc::socket_path()?;
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            if UnixStream::connect(&path).is_ok() {
                return Err("служба уже запущена".into());
            }
            // Файл остался от упавшей службы — убираем и занимаем заново.
            std::fs::remove_file(&path)?;
            UnixListener::bind(&path)?
        }
        Err(e) => return Err(e.into()),
    };
    crate::ipc::start(listener, tx)?;
    Ok(())
}

/// When the config file was last changed.
pub(crate) fn config_mtime() -> Option<std::time::SystemTime> {
    config_path()
        .and_then(|p| std::fs::metadata(p).ok())
        .and_then(|m| m.modified().ok())
}

/// Следит за ярлыками и присылает новый список программ.
fn watch_apps(settings: Arc<Mutex<Settings>>, tx: Sender<Msg>) {
    let mut watcher = match Watcher::new(&settings.lock().unwrap_or_else(|p| p.into_inner())) {
        Ok(w) => w,
        Err(e) => {
            eprintln!("Не удалось следить за ярлыками: {e}");
            return;
        }
    };
    std::thread::spawn(move || {
        while watcher.wait().is_ok() {
            // The settings as they are now: a reload may have changed them.
            let now = settings.lock().unwrap_or_else(|p| p.into_inner()).clone();
            if tx.send(Msg::Apps(mimshel_apps::load_all(&now))).is_err() {
                break;
            }
        }
    });
}

/// Рисует окно с набранным текстом в PNG. Для «Программ», если доступен
/// экран, берёт его размер и снимок для фона; иначе — 1920×1080, ровный фон.
pub fn snapshot(panel: Panel, text: &str, file: &str) -> Result<()> {
    let config = load_config();
    set_scale(&config);
    let start = Instant::now();
    let mut fonts = Fonts::new(&config.font);
    let mut icons = Icons::new(&config.icon_theme);
    let apps = mimshel_apps::load(&app_settings(&config));
    eprintln!("Загрузка: {:?}", start.elapsed());
    let keys = text.chars().map(|c| KeyPress::plain(Key::Char(c)));
    let start = Instant::now();
    let frame = match panel {
        Panel::Overview => {
            let display = Display::connect()?;
            Overview::open(&display).render(&display, &mut fonts, config.language)?
        }
        Panel::Search => {
            let mut s = SearchPanel::new(apps);
            s.set_language(config.language);
            keys.for_each(|k| {
                s.key(k);
            });
            s.render(&mut fonts, &mut icons)
        }
        Panel::Apps => {
            let display = Display::connect().ok();
            let size = display.as_ref().map_or((1920, 1080), |d| {
                let (w, h) = d.screen_size();
                (u32::from(w), u32::from(h))
            });
            let shot = display.and_then(|d| d.capture_screen().ok());
            let mut l = AppsPanel::new(apps, size, grid(&config));
            l.set_language(config.language);
            keys.for_each(|k| {
                l.key(k);
            });
            let k = mimshel_render::scale();
            let px = |v| mimshel_render::to_px(v, k);
            let background = backdrop(shot.as_ref(), (px(size.0), px(size.1)));
            l.render(&background, k, &mut fonts, &mut icons)
        }
    };
    eprintln!("Рисование: {:?}", start.elapsed());
    frame.save_png(file)?;
    Ok(())
}
