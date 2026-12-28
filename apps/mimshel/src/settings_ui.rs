//! `mimshel settings [PAGE]`: the System Settings window (`crates/settings`).
//!
//! A process of its own, like the terminal: applying most settings restarts
//! the service, and the window must outlive that (a crash here does not
//! touch the dock either). Changes are written and applied the way
//! `mimshel set` does it, one after another on a worker thread, so the
//! window never waits for an apply.

#[path = "settings_history.rs"]
mod history;
#[path = "settings_ui_pages.rs"]
mod page_requests;
#[path = "settings_programs.rs"]
mod programs;
use mimshel_settings::view::history::{Change, reversible};

use std::collections::HashMap;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::time::{Duration, Instant};

use mimshel_core::config::Config;
use mimshel_core::i18n::{Language, t};
use mimshel_core::shortcuts::{Binding, Chord};
use mimshel_icons::Icons;
use mimshel_settings::{Action, Env, LINKS, SettingsView, view};
use mimshel_setup::config_store::{Store, config_store};
use mimshel_setup::displays::{self, Output};
use mimshel_setup::shortcuts;
use mimshel_setup::themes;
use mimshel_text::Fonts;
use tiny_skia::Pixmap;

use crate::platform::{Display, Event};
use crate::settings_system as system;
use crate::ui::load_config;

/// Class of the window: the dock and the menu bar know it by this.
pub const WINDOW_CLASS: &str = "mimshel-settings";

/// Clock formats the menu bar page offers (plus the one set now).
const CLOCKS: [&str; 5] = [
    "%a %-d %b  %H:%M",
    "%a %H:%M",
    "%-d %b  %H:%M",
    "%a %-d %b  %-I:%M %p",
    "%H:%M",
];

enum Msg {
    Page(String),
    Undo(Vec<Change>),
    Pins(Vec<String>),
    Programs(u64, view::programs::Programs),
    Config(u64, Box<Config>),
    Paste(u64, Option<String>),
    Decoder(String),
    Shortcuts(Result<Vec<Binding>, &'static str>),
    Rebound(
        Result<Binding, &'static str>,
        Result<Vec<Binding>, &'static str>,
    ),
    Devices(u64, mimshel_settings::Devices),
    Pad(
        u64,
        u64,
        Option<mimshel_setup::trackpad::Target>,
        Vec<String>,
        HashMap<String, String>,
    ),
    System(
        u64,
        Hardware,
        Vec<mimshel_settings::Monitor>,
        HashMap<String, String>,
    ),
    X(Event, Instant),
    Thumb(String, Pixmap),
    /// A setting was applied: an error to show, if any.
    Applied(String, Result<(), String>),
    /// New display settings are on the screen; these were before them.
    Tried(Trying),
    /// A second went by (the countdown of «Keep these display settings?»).
    Tick,
    /// The picture chosen for the wallpaper.
    Picked(Result<Option<String>, String>),
    /// What the checks of the setup found (the Status page).
    Health(mimshel_settings::Health),
}

/// Work for the worker thread, done one after another.
enum Job {
    Decoder,
    ReadShortcuts,
    Rebind(Binding, Chord),
    Set(String, String),
    SetPad(Option<Arc<PadTarget>>, String, String),
    Conditional(Vec<Change>),
    /// Keep the display settings on the screen (Xfce's profile).
    SaveDisplays,
    /// Go back to these display settings.
    Restore(Trying),
    /// Mend what the checks found, as `mimshel doctor --fix` does.
    Fix,
}

/// How long «Keep these display settings?» waits before going back.
const KEEP_SECONDS: u64 = 15;

/// Exit code: 0 — closed, 1 — no screen.
pub fn run(page: Option<&str>) -> i32 {
    let config = crate::ui::config_path()
        .map(|p| config_store(p).preview())
        .unwrap_or_default();
    crate::ui::set_scale(&config);
    let d = match Display::connect() {
        Ok(d) => Arc::new(d),
        Err(e) => {
            eprintln!("Нет экрана: {e}");
            return 1;
        }
    };
    // Already open: bring that window forward instead of a second one.
    if matches!(page, Some("catalog" | "pexels")) {
        return match crate::catalog::window(&d, &config) {
            Ok(()) => 0,
            Err(e) => {
                eprintln!("Каталог обоев: {e}");
                1
            }
        };
    }
    if d.raise_app_window(WINDOW_CLASS) {
        if let Some(page) = page
            && let Err(e) = page_requests::forward(page)
        {
            eprintln!("Не передать раздел настроек «{page}»: {e}");
            return 1;
        }
        return 0;
    }
    match window(&d, config, page) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("Окно настроек: {e}");
            1
        }
    }
}

fn window(
    d: &Arc<Display>,
    config: mimshel_core::config::Config,
    page: Option<&str>,
) -> crate::platform::Result<()> {
    let lang = config.language;
    let mut environment = env(&config, &[]);
    environment.shortcuts &= d.can(crate::platform::Capability::ShortcutCapture);
    if let Err(e) = d.watch_input_devices() {
        eprintln!("Trackpad: {e}");
    }
    environment.trackpad = d.trackpad_capable();
    let native_shortcuts = environment.shortcuts;
    let mut hardware = HashMap::from([
        ("keyboard.reading".to_string(), "true".to_string()),
        ("display.reading".to_string(), "true".to_string()),
    ]);
    let mut monitors = Vec::new();
    let mut view = SettingsView::new(lang, window_values(d, &config, &hardware), environment);
    if let Some(path) = crate::ui::config_path() {
        view.set_pins(config_store(path).favorites());
    }
    if let Some(page) = page {
        view.request_page(page);
    }
    let win = d.create_app_window(
        WINDOW_CLASS,
        t(lang, "settings.title"),
        view::SIZE,
        view::MIN_SIZE,
    )?;
    let (tx, rx) = mpsc::channel();
    let _pages = page_requests::Listener::start(tx.clone()).inspect_err(|e| {
        eprintln!("Переход между разделами настроек недоступен: {e}");
    });
    win.show(d)?;
    let mut fonts = Fonts::new(&config.font);
    let mut icons = Icons::new(&config.icon_theme);

    let topology = Arc::new(AtomicU64::new(0));
    {
        let topology = Arc::clone(&topology);
        let d = Arc::clone(d);
        let tx = tx.clone();
        std::thread::spawn(move || {
            while let Ok(ev) = d.next_event() {
                if matches!(ev, Event::InputDeviceAdded | Event::InputDevicesChanged) {
                    topology.fetch_add(1, Ordering::Release);
                }
                // Timestamp before batching so a redraw does not shorten a test click.
                if tx.send(Msg::X(ev, Instant::now())).is_err() {
                    break;
                }
            }
        });
    }
    let jobs = worker(tx.clone());
    // An unrelated config write may be waiting on another process. Display
    // trials must always have a clear path to the time-limited rollback.
    let display_jobs = worker(tx.clone());
    let mut confirm_after = Instant::now();
    if native_shortcuts {
        let _ = jobs.send(Job::ReadShortcuts);
    }
    let mut capturing = false;
    let mut pending_close = false;
    let mut writes = PendingWrites::default();
    let mut screens = SystemReader::new(tx.clone(), |id| Hardware::Display.read(id));
    let mut keyboards = SystemReader::new(tx.clone(), |id| Hardware::Keyboard.read(id));
    let mut last_page = "";
    let mut testing = None;
    let mut devices = SystemReader::new(tx.clone(), |id| Msg::Devices(id, system::devices()));
    let mut pad: Option<Arc<PadTarget>> = None;
    let observed = Arc::clone(&topology);
    let applications = Arc::clone(d);
    let settings_window = win.id();
    let mut pads = SystemReader::new(tx.clone(), move |id| {
        let epoch = observed.load(Ordering::Acquire);
        let (target, values) = mimshel_setup::trackpad::snapshot();
        let apps = applications
            .program_windows()
            .into_iter()
            .filter(|&w| w != settings_window)
            .filter_map(|w| applications.swipe_app(w))
            .filter(|name| {
                !matches!(
                    name.as_str(),
                    "desktop" | "dock" | "menubar" | "mimshel-settings"
                )
            })
            .collect();
        Msg::Pad(id, epoch, target, apps, values)
    });
    let mut gallery = Vec::new();
    let mut configs = ConfigReader::new(crate::ui::config_path().map(config_store), tx.clone());
    configs.refresh();
    let mut decoder_pending = false;
    {
        let tx = tx.clone();
        std::thread::spawn(move || {
            while tx.send(Msg::Tick).is_ok() {
                std::thread::sleep(Duration::from_secs(1));
            }
        });
    }
    // Display settings being tried: what to go back to, and by when.
    let mut trying = Trying(None);
    // A display change is at the worker and has not answered yet.
    let mut display_job = false;
    // Refresh on entry, including after a change made on another page.
    let mut health_visible = false;

    let mut dirty = true;
    // The last frame sent (pixel size and RGBA), and whether the window
    // lost what it showed (Expose: send it all).
    let mut shown: Option<(u32, u32, Vec<u8>)> = None;
    let mut exposed = true;
    loop {
        if dirty {
            if testing != view.gesture_test() {
                testing = view.gesture_test();
                if let Err(e) = d.set_gesture_test(win.id(), testing) {
                    eprintln!("Trackpad test failed: {e}");
                }
            }
            if view.page_id() != last_page {
                last_page = view.page_id();
                if matches!(last_page, "apps" | "menubar") {
                    configs.programs = Some(last_page == "apps");
                    configs.refresh();
                } else {
                    configs.programs = None;
                }
                match last_page {
                    "displays" => screens.refresh(),
                    "keyboard" => keyboards.refresh(),
                    "devices" => devices.refresh(),
                    "trackpad" => pads.refresh(),
                    _ => {}
                }
            }
            // Dynamic device names can also be found via global search.
            if view.searching() {
                if devices.id == 0 {
                    devices.refresh();
                }
                if pads.id == 0 {
                    pads.refresh();
                }
            }
            if view.page_id() == "wallpaper" && gallery != view.wallpapers() {
                gallery = view.wallpapers();
                request_thumbs(&view, d.scale(), &tx);
            }
            dirty = false;
            let start = std::time::Instant::now();
            let size = win.size(d).unwrap_or(view::SIZE);
            let frame = view.render(size, &mut fonts, &mut icons);
            let drawn = start.elapsed();
            // Only what changed since the last frame (a hover moves a few
            // rows); the whole window when its size changed or after Expose.
            let pixmap = frame.pixmap();
            let same = shown
                .as_ref()
                .is_some_and(|(w, h, _)| (*w, *h) == (pixmap.width(), pixmap.height()));
            let rect = match (&shown, same && !exposed) {
                (Some((_, _, before)), true) => changed(before, pixmap),
                _ => Some((0, 0, pixmap.width(), pixmap.height())),
            };
            if let Some(rect) = rect {
                win.present_rect(d, frame, rect)?;
                d.sync()?;
            }
            match &mut shown {
                Some((w, h, before)) if same => {
                    before.copy_from_slice(pixmap.data());
                    (*w, *h) = (pixmap.width(), pixmap.height());
                }
                _ => shown = Some((pixmap.width(), pixmap.height(), pixmap.data().to_vec())),
            }
            exposed = false;
            if mimshel_core::names::flag("TIMING") {
                eprintln!(
                    "кадр {size:?}: рисование {drawn:?}, всего {:?}",
                    start.elapsed()
                );
            }
        }
        let first = if view.animating_preview() {
            match rx.recv_timeout(Duration::from_millis(33)) {
                Ok(msg) => msg,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    view.advance_preview();
                    dirty = true;
                    continue;
                }
            }
        } else if let Ok(msg) = rx.recv() {
            msg
        } else {
            return Ok(());
        };
        // Everything that came meanwhile, then one frame: a fast pointer
        // sends many motions, and drawing each would fall behind it.
        let batch: Vec<Msg> = std::iter::once(first).chain(rx.try_iter()).collect();
        for msg in batch {
            if pending_close && matches!(msg, Msg::X(_, _) | Msg::Picked(_)) {
                continue;
            }
            if matches!(msg, Msg::Tick) && view.page_id() == "wallpaper" && !decoder_pending {
                decoder_pending = jobs.send(Job::Decoder).is_ok();
            }
            if matches!(msg, Msg::Tick) && writes.count == 0 {
                configs.poll();
            }
            let action = match msg {
                Msg::Page(id) => {
                    if pending_close || display_job || trying.0.is_some() {
                        continue;
                    }
                    view.request_page(&id)
                }
                Msg::Undo(changes) => {
                    if writes.count == 1 {
                        view.offer_undo(changes)
                    }
                    Action::Nothing
                }
                Msg::Pins(keys) => {
                    view.set_pins(keys);
                    Action::Redraw
                }
                Msg::Programs(id, entries) => {
                    if !configs.current(id, &writes) || !view.set_programs(entries) {
                        continue;
                    }
                    Action::Redraw
                }
                Msg::Config(id, config) => {
                    if !configs.current(id, &writes) {
                        continue;
                    }
                    if config.language != view.language() {
                        win.set_title(d, t(config.language, "settings.title"))?;
                    }
                    mimshel_core::theme::apply(&config);
                    view.set_values(config.language, window_values(d, &config, &hardware));
                    Action::Redraw
                }
                Msg::Paste(id, text) => view.pasted(id, text),
                Msg::Decoder(decoder) => {
                    decoder_pending = false;
                    view.set_decoder(decoder)
                }
                Msg::Shortcuts(bindings) => {
                    view.set_shortcuts(bindings, None);
                    Action::Redraw
                }
                Msg::Rebound(result, bindings) => {
                    view.set_status(None);
                    view.set_shortcuts(bindings, result.as_ref().ok());
                    if let Err(problem) = result {
                        pending_close = false;
                        view.shortcut_problem(problem);
                    }
                    if pending_close {
                        Action::Close
                    } else {
                        Action::Redraw
                    }
                }
                Msg::X(ev, at) => match ev {
                    Event::GestureTest(sample) => view.test_gesture(sample),
                    Event::InputDeviceAdded | Event::InputDevicesChanged => {
                        pad = None;
                        if pads.id != 0 {
                            view.set_pad(HashMap::new(), d.trackpad_capable(), true);
                            pads.refresh();
                        }
                        Action::Redraw
                    }
                    Event::ShortcutFocusLost => {
                        view.stop_recording(false);
                        Action::Redraw
                    }
                    Event::Shortcut { press, symbol } => view.record_key(press, symbol),
                    Event::Expose { .. } | Event::Configure { .. } => {
                        exposed = true;
                        Action::Redraw
                    }
                    Event::Close { window } if window == win.id() => view.request_close(),
                    Event::Button {
                        x,
                        y,
                        button,
                        window,
                    } if window == win.id() => {
                        view.pointer_down(f32::from(x), f32::from(y), button, at)
                    }
                    Event::Release { button, window, .. } if window == win.id() => {
                        view.pointer_up(button, at)
                    }
                    Event::Motion { x, y, .. } => view.motion(f32::from(x), f32::from(y)),
                    Event::Leave { .. } => view.leave(),
                    Event::Key(k)
                        if trying.0.is_some()
                            && k.key == mimshel_core::input::Key::Return
                            && at < confirm_after =>
                    {
                        // Do not let key repeat from selecting the mode confirm it.
                        confirm_after = confirm_after.max(at + Duration::from_millis(250));
                        Action::Nothing
                    }
                    Event::Key(k) => view.key(k),
                    _ => Action::Nothing,
                },
                Msg::Thumb(value, pixmap) => {
                    view.set_thumb(value, pixmap);
                    Action::Redraw
                }
                Msg::Applied(key, result) => {
                    if !key.starts_with("display") && key != "health.fix" {
                        writes.finish();
                    }
                    if result.is_err() {
                        pending_close = false;
                    }
                    if native_shortcuts && key == "keyboard.snap" {
                        let _ = jobs.send(Job::ReadShortcuts);
                    }
                    if key.starts_with("device.pad.") {
                        pads.written();
                    } else if key.starts_with("device.") {
                        devices.written();
                    }
                    if key.starts_with("display") {
                        display_job = false;
                        screens.refresh();
                    } else if key.starts_with("keyboard.") {
                        keyboards.refresh();
                    }
                    // Even a rejected write needs a fresh snapshot to undo
                    // the optimistic value. Do not rewind a later edit.
                    if writes.count == 0 && !key.starts_with("display") {
                        configs.refresh();
                    }
                    let lang = view.language();
                    if let Err(e) = &result {
                        writes.error = Some(t(lang, "settings.failed").replace("{e}", e));
                    }
                    match &writes.error {
                        Some(e) => view.set_status(Some(e.clone())),
                        None if writes.count != 0 => {}
                        None if key == "health.fix" => view.set_status(None),
                        None => view.applied(),
                    }
                    if key == "health.fix" {
                        // The service and the panel need a moment to come up
                        // before the checks can tell whether it helped.
                        view.set_health(None);
                        if !pending_close {
                            request_health(&tx, Duration::from_secs(3));
                        }
                    }
                    let follow_up = view.field_applied(&key, &result);
                    if pending_close {
                        Action::Close
                    } else {
                        follow_up.unwrap_or(Action::Redraw)
                    }
                }
                Msg::Tried(trial) => {
                    display_job = false;
                    trying = trial;
                    if pending_close {
                        Action::Close
                    } else {
                        view.set_status(None);
                        confirm_after = Instant::now() + Duration::from_millis(650);
                        view.set_confirm(Some(KEEP_SECONDS as u32));
                        Action::Redraw
                    }
                }
                Msg::Tick => match &trying.0 {
                    Some((_, by)) => {
                        let left = by
                            .saturating_duration_since(Instant::now())
                            .as_secs_f32()
                            .ceil() as u32;
                        if left == 0 {
                            Action::Revert
                        } else {
                            view.set_confirm(Some(left));
                            Action::Redraw
                        }
                    }
                    None => view.tick(),
                },
                Msg::Picked(Ok(Some(path))) => Action::Set("look.wallpaper".into(), path),
                Msg::Picked(Ok(None)) => Action::Nothing,
                Msg::Picked(Err(e)) => {
                    view.set_status(Some(e));
                    Action::Redraw
                }
                Msg::System(id, kind, found, values) => {
                    match kind {
                        Hardware::Display if id == screens.id => monitors = found,
                        Hardware::Keyboard if id == keyboards.id => {}
                        _ => continue,
                    }
                    hardware.retain(|key, _| !key.starts_with(kind.prefix()));
                    hardware.extend(values);
                    view.set_system(monitors.clone(), &hardware);
                    Action::Redraw
                }
                Msg::Pad(id, epoch, device, apps, values) => {
                    if !pads.current(id) || epoch != topology.load(Ordering::Acquire) {
                        continue;
                    }
                    let changed = pad.as_ref().map(|p| &p.device) != device.as_ref();
                    pad = device.map(|device| {
                        Arc::new(PadTarget {
                            device,
                            epoch,
                            topology: Arc::clone(&topology),
                        })
                    });
                    let apps_changed = view.set_swipe_apps(apps);
                    if !view.set_pad(values, d.trackpad_capable(), changed) && !apps_changed {
                        continue;
                    }
                    Action::Redraw
                }
                Msg::Devices(id, data) => {
                    if !devices.current(id) || !view.set_inventory(data) {
                        continue;
                    }
                    Action::Redraw
                }
                Msg::Health(health) => {
                    view.set_health(Some(health));
                    Action::Redraw
                }
            };
            if capturing != view.recording_shortcut() {
                capturing = view.recording_shortcut();
                if !win.capture_shortcut(d, capturing)? {
                    view.stop_recording(true);
                    capturing = false;
                }
                dirty = true;
            }
            let visible = view.page_id() == "health";
            if visible && !health_visible && !view.checking_health() {
                view.set_health(None);
                request_health(&tx, Duration::ZERO);
                dirty = true;
            }
            health_visible = visible;
            match action {
                Action::Copy(text) => crate::platform::copy_text(text, false),
                Action::Paste(id) => {
                    let tx = tx.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(Msg::Paste(id, crate::platform::clipboard_text(false)));
                    });
                }
                Action::ReadShortcuts => {
                    let _ = jobs.send(Job::ReadShortcuts);
                    dirty = true;
                }
                Action::Rebind(old, next) => {
                    let _ = jobs.send(Job::Rebind(old, next));
                    dirty = true;
                }
                Action::Nothing => {}
                Action::Redraw => dirty = true,
                // One display change at a time, each confirmed before the
                // next. A second click while the first was still being
                // applied took the unconfirmed mode for «how it was», and
                // the timed revert then went back to a mode the monitor
                // may not show at all.
                Action::Set(key, _)
                    if key.starts_with("display.") && (display_job || trying.0.is_some()) => {}
                Action::CheckHealth => {
                    request_health(&tx, Duration::ZERO);
                    dirty = true;
                }
                Action::FixHealth => {
                    let _ = jobs.send(Job::Fix);
                    dirty = true;
                }
                Action::Set(key, _) if key == "system.retry" => {
                    let kind = if view.page_id() == "displays" {
                        screens.refresh();
                        Hardware::Display
                    } else {
                        keyboards.refresh();
                        Hardware::Keyboard
                    };
                    hardware.insert(format!("{}reading", kind.prefix()), "true".into());
                    view.set_system(monitors.clone(), &hardware);
                    dirty = true;
                }
                Action::Set(key, _) if key == "device.refresh" => {
                    devices.refresh();
                }
                Action::Conditional(changes) => {
                    if writes.count == 0 && !changes.is_empty() {
                        applying(&mut view, &changes[0].key);
                        jobs.send(Job::Conditional(changes))
                            .map_err(|e| e.to_string())?;
                        writes.start();
                    }
                    dirty = true;
                }
                Action::Set(key, value) => {
                    view.offer_undo(Vec::new());
                    let display = key.starts_with("display.");
                    applying(&mut view, &key);
                    let queue = if display { &display_jobs } else { &jobs };
                    let job = if key.starts_with("device.pad.") {
                        pads.writing();
                        Job::SetPad(pad.clone(), key, value)
                    } else {
                        if key.starts_with("device.") {
                            devices.writing();
                        }
                        Job::Set(key, value)
                    };
                    queue.send(job).map_err(|e| e.to_string())?;
                    if display {
                        display_job = true;
                    } else {
                        writes.start();
                    }
                    dirty = true;
                }
                Action::Keep => {
                    if trying.0.take().is_some() {
                        display_job = display_jobs.send(Job::SaveDisplays).is_ok();
                    }
                    view.set_confirm(None);
                    dirty = true;
                }
                Action::Revert => {
                    if trying.0.is_some() {
                        let trial = std::mem::replace(&mut trying, Trying(None));
                        display_job = display_jobs.send(Job::Restore(trial)).is_ok();
                    }
                    view.set_confirm(None);
                    dirty = true;
                }
                Action::Catalog => {
                    if let Err(e) = crate::catalog::open() {
                        view.set_status(Some(e.to_string()));
                        dirty = true;
                    }
                }
                Action::PickWallpaper | Action::PickVideo => {
                    let lang = view.language();
                    let tx = tx.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(Msg::Picked(crate::desktop_wallpaper::choose(
                            lang,
                            action == Action::PickVideo,
                        )));
                    });
                }
                Action::Open(command) => {
                    if let Some((program, args)) = command.split_first() {
                        let mut cmd = Command::new(program);
                        cmd.args(args);
                        if let Err(e) = crate::ui::spawn_detached(cmd) {
                            eprintln!("Не удалось открыть «{program}»: {e}");
                        }
                    }
                }
                Action::Close
                    if display_job
                        || view.saving_shortcut()
                        || view.repairing_health()
                        || writes.count > 0 =>
                {
                    pending_close = true
                }
                Action::Close => {
                    if capturing {
                        win.capture_shortcut(d, false)?;
                    }
                    // Closed while trying display settings: not kept.
                    drop(trying);
                    win.destroy(d)?;
                    return Ok(());
                }
            }
        }
    }
}

/// Where `now` differs from `before` (a frame of the same size), in
/// pixels `(x0, y0, x1, y1)`; `None` — nothing changed.
fn changed(before: &[u8], now: &Pixmap) -> Option<(u32, u32, u32, u32)> {
    let w = now.width() as usize;
    let row = w * 4;
    let data = now.data();
    let (mut x0, mut x1, mut y0, mut y1) = (w, 0, None, 0);
    for (y, (a, b)) in before.chunks(row).zip(data.chunks(row)).enumerate() {
        if a == b {
            continue;
        }
        y0.get_or_insert(y);
        y1 = y + 1;
        let px = |r: &[u8], x: usize| [r[x * 4], r[x * 4 + 1], r[x * 4 + 2], r[x * 4 + 3]];
        if let Some(first) = (0..x0).find(|&x| px(a, x) != px(b, x)) {
            x0 = first;
        }
        if let Some(last) = (x1..w).rev().find(|&x| px(a, x) != px(b, x)) {
            x1 = last + 1;
        }
    }
    let y0 = y0?;
    Some((x0 as u32, y0 as u32, x1.max(x0 + 1) as u32, y1 as u32))
}

/// «Applying…» — and whether Mimshel restarts for it.
fn applying(view: &mut SettingsView, key: &str) {
    let lang = view.language();
    let text = if !system::is_system(key)
        && !key.starts_with("manage.")
        && key != "local.favorites"
        && crate::setup::restarts_service(key)
    {
        t(lang, "settings.restarting")
    } else {
        t(lang, "settings.applying")
    };
    view.set_status(Some(text.to_string()));
}

/// Display settings being tried and not yet kept: the outputs to go back to
/// and the moment to do it. Going back is tied to this value, not to one
/// branch of the window's loop: however the window ends while a change is
/// unconfirmed — closed, an error from the screen, a panic — the old
/// settings return. A mode the monitor cannot show must not stay.
struct Trying(Option<(Vec<Output>, Instant)>);

impl Trying {
    fn restore(&mut self) -> Result<(), String> {
        match self.0.take() {
            Some((before, _)) => revert(&before),
            None => Ok(()),
        }
    }
}

impl Drop for Trying {
    fn drop(&mut self) {
        if let Err(e) = self.restore() {
            eprintln!("Не вернуть прежние настройки экранов: {e}");
        }
    }
}

/// Put the outputs back as they were; asked twice, and if that fails too,
/// let xrandr choose (`--auto`) so that at least a picture comes back.
fn revert(before: &[Output]) -> Result<(), String> {
    displays::apply(before)
        .or_else(|_| {
            std::thread::sleep(Duration::from_millis(500));
            displays::apply(before)
        })
        .inspect_err(|_| {
            let _ = Command::new("xrandr").arg("--auto").status();
        })
}

// A settings write may wait behind another operation. Recheck the
// topology both before the probe and immediately before applying it.
struct PadTarget {
    device: mimshel_setup::trackpad::Target,
    epoch: u64,
    topology: Arc<AtomicU64>,
}

impl PadTarget {
    fn apply(&self, key: &str, value: &str) -> Option<()> {
        mimshel_setup::trackpad::set_if_current(
            &self.device,
            key.strip_prefix("device.pad.")?,
            value,
            || self.topology.load(Ordering::Acquire) == self.epoch,
        )
    }
}

// This reader can wait for the migration lock without blocking input or
// delaying the display rollback timer. Store::load rereads under the lock.
struct ConfigReader {
    id: u64,
    programs: Option<bool>,
    request: Sender<(u64, Option<bool>)>,
}

impl ConfigReader {
    fn new(store: Option<Store>, tx: Sender<Msg>) -> Self {
        use std::os::unix::fs::MetadataExt;
        let (request, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let Some(store) = store else { return };
            let mut last = None;
            while let Ok(first) = rx.recv() {
                let (id, programs) = rx.try_iter().last().unwrap_or(first);
                // Probe the path, including its inode after atomic rename.
                // Take the stamp *before* reading: an edit during the read
                // must still be detected on the next poll.
                let stamp = store.path.metadata().ok().map(|m| {
                    (
                        m.ino(),
                        m.len(),
                        m.mtime(),
                        m.mtime_nsec(),
                        m.ctime(),
                        m.ctime_nsec(),
                    )
                });
                if last == Some((id, stamp)) {
                    continue;
                }
                let config = store.load();
                last = Some((id, stamp));
                if let Some(include_apps) = programs {
                    let entries = programs::read(&config, include_apps);
                    let _ = tx.send(Msg::Programs(id, entries));
                }
                if tx.send(Msg::Config(id, Box::new(config))).is_err() {
                    break;
                }
            }
        });
        Self {
            id: 0,
            request,
            programs: None,
        }
    }

    fn poll(&self) {
        let _ = self.request.send((self.id, self.programs));
    }

    fn refresh(&mut self) {
        self.id += 1;
        self.poll();
    }

    fn current(&self, id: u64, writes: &PendingWrites) -> bool {
        id == self.id && writes.count == 0
    }
}

#[derive(Default)]
struct PendingWrites {
    count: usize,
    error: Option<String>,
}

impl PendingWrites {
    fn start(&mut self) {
        if self.count == 0 {
            self.error = None;
        }
        self.count += 1;
    }

    fn finish(&mut self) {
        self.count -= 1;
    }
}

// Even if the window disappears on a display error, drain accepted writes
// before the settings process exits.
struct Jobs {
    sender: Option<Sender<Job>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Jobs {
    fn send(&self, job: Job) -> Result<(), mpsc::SendError<Job>> {
        self.sender.as_ref().unwrap().send(job)
    }
}

impl Drop for Jobs {
    fn drop(&mut self) {
        self.sender.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The thread that writes and applies settings, one at a time, in order.
fn worker(tx: Sender<Msg>) -> Jobs {
    let (jobs, rx) = mpsc::channel::<Job>();
    let thread = std::thread::spawn(move || {
        while let Ok(job) = rx.recv() {
            let msg = match job {
                Job::Decoder => Msg::Decoder(crate::ipc::wallpaper_decoder().unwrap_or_default()),
                Job::ReadShortcuts => Msg::Shortcuts(shortcuts::list()),
                Job::Rebind(old, next) => {
                    let result = shortcuts::rebind(&old, &next).map(|()| Binding {
                        keys: next.accelerator(),
                        ..old
                    });
                    Msg::Rebound(result, shortcuts::list())
                }
                Job::Set(key, value) if key == "local.favorites" => {
                    let result = crate::ui::config_path()
                        .ok_or_else(|| "Нет папки настроек".to_owned())
                        .and_then(|path| {
                            let store = config_store(path);
                            store.save_favorites(&value).map_err(|e| {
                                let _ = tx.send(Msg::Pins(store.favorites()));
                                e.to_string()
                            })
                        });
                    Msg::Applied(key, result)
                }
                Job::Conditional(changes) => {
                    let result = history::write(&changes, true);
                    Msg::Applied("settings.history".into(), result.map(|_| ()))
                }
                Job::Set(key, value) if reversible(&key) => {
                    let changes = [Change {
                        key: key.clone(),
                        expected: String::new(),
                        value,
                    }];
                    let result = history::write(&changes, false).map(|undo| {
                        let _ = tx.send(Msg::Undo(undo));
                    });
                    Msg::Applied(key, result)
                }
                Job::Set(key, value) if key.starts_with("manage.") => {
                    let result = programs::apply(&key, &value);
                    Msg::Applied(key, result)
                }
                Job::SetPad(target, key, value) => {
                    let result = target
                        .and_then(|t| t.apply(&key, &value))
                        .ok_or_else(system::device_error);
                    Msg::Applied(key, result)
                }
                Job::Set(key, value) if key.starts_with("device.") => {
                    let result = system::set_device(&key, &value);
                    Msg::Applied(key, result)
                }
                Job::Set(key, value) if key.starts_with("display.") => {
                    let before = displays::outputs();
                    match system::changed_outputs(&before, &key, &value) {
                        Some(new) => {
                            // Own the rollback before changing the display. A lost
                            // reply or a discarded message also drops this guard.
                            let mut trial = Trying(Some((before, Instant::now())));
                            match displays::apply(&new) {
                                Ok(()) => {
                                    if let Some((_, deadline)) = &mut trial.0 {
                                        *deadline =
                                            Instant::now() + Duration::from_secs(KEEP_SECONDS);
                                    }
                                    Msg::Tried(trial)
                                }
                                Err(e) => Msg::Applied(key, Err(e)),
                            }
                        }
                        None if before.is_empty() => Msg::Applied(
                            key,
                            Err(t(
                                mimshel_core::i18n::language_from_config(),
                                "settings.read_failed",
                            )
                            .into()),
                        ),
                        None => Msg::Applied(key, Ok(())),
                    }
                }
                Job::Set(key, value) if key.starts_with("keyboard.") => {
                    let result = system::change_keyboard(&key, &value);
                    Msg::Applied(key, result)
                }
                Job::Set(key, value)
                    if key == "look.wallpaper" && !crate::desktop_wallpaper::valid(&value) =>
                {
                    Msg::Applied(
                        key,
                        Err(t(load_config().language, "wallpaper.invalid").into()),
                    )
                }
                Job::Set(key, value) => {
                    let result = match crate::setup::write_setting(&key, &value, true) {
                        Ok(key) => crate::setup::apply_setting_checked(&key),
                        Err(
                            crate::setup::SetError::Value(_, e) | crate::setup::SetError::Write(e),
                        ) => Err(e),
                    };
                    Msg::Applied(key, result)
                }
                Job::SaveDisplays => {
                    let result = displays::query()
                        .filter(|outputs| !outputs.is_empty())
                        .ok_or_else(|| {
                            t(
                                mimshel_core::i18n::language_from_config(),
                                "settings.read_failed",
                            )
                            .to_owned()
                        })
                        .and_then(|outputs| displays::save(&outputs));
                    Msg::Applied("display".into(), result)
                }
                Job::Restore(mut trial) => Msg::Applied("display".into(), trial.restore()),
                Job::Fix => Msg::Applied("health.fix".into(), crate::setup::fix_health()),
            };
            let _ = tx.send(msg);
        }
    });
    Jobs {
        sender: Some(jobs),
        thread: Some(thread),
    }
}

/// Run the checks of the setup off the main thread (they start dozens of
/// small programs) and send what they found; `after` — wait first.
fn request_health(tx: &Sender<Msg>, after: Duration) {
    let tx = tx.clone();
    std::thread::spawn(move || {
        std::thread::sleep(after);
        let _ = tx.send(Msg::Health(crate::setup::health()));
    });
}

fn window_values(
    d: &Display,
    config: &mimshel_core::config::Config,
    hardware: &HashMap<String, String>,
) -> HashMap<String, String> {
    let mut values = mimshel_settings::values(config);
    values.extend(hardware.clone());
    values.insert("session.video".into(), d.movie_playback().to_string());
    values.insert(
        "session.battery".into(),
        crate::status::read_battery()
            .is_some_and(|b| b.state == "discharging")
            .to_string(),
    );
    values.insert(
        "session.external".into(),
        (config.desktop && config.wallpaper_external && d.foreign_desktops(0).0).to_string(),
    );
    values
}

#[derive(Clone, Copy)]
enum Hardware {
    Display,
    Keyboard,
}

impl Hardware {
    fn prefix(self) -> &'static str {
        match self {
            Self::Display => "display.",
            Self::Keyboard => "keyboard.",
        }
    }

    fn read(self, id: u64) -> Msg {
        let mut monitors = Vec::new();
        let data = match self {
            Self::Display => displays::query().map(|outputs| {
                monitors = system::monitors(&outputs);
                system::display_values(&outputs)
            }),
            Self::Keyboard => {
                mimshel_setup::keyboards::query().map(|k| system::keyboard_values(&k))
            }
        };
        let values = data.unwrap_or_else(|| {
            HashMap::from([(format!("{}failed", self.prefix()), "true".into())])
        });
        Msg::System(id, self, monitors, values)
    }
}

// Keep blocking queries out of the window and display rollback worker.
struct SystemReader {
    id: u64,
    request: Sender<u64>,
    pending: usize,
}

impl SystemReader {
    fn new(tx: Sender<Msg>, read: impl Fn(u64) -> Msg + Send + 'static) -> Self {
        let (request, rx) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok(first) = rx.recv() {
                let id = rx.try_iter().last().unwrap_or(first);
                if tx.send(read(id)).is_err() {
                    break;
                }
            }
        });
        Self {
            id: 0,
            request,
            pending: 0,
        }
    }
    fn current(&self, id: u64) -> bool {
        self.pending == 0 && self.id == id
    }
    fn writing(&mut self) {
        self.pending += 1;
    }
    fn written(&mut self) {
        self.pending -= 1;
        self.refresh();
    }
    fn refresh(&mut self) {
        if self.pending == 0 {
            self.id += 1;
            let _ = self.request.send(self.id);
        }
    }
}

/// Thumbnails of the wallpapers that have none yet, drawn off the main
/// thread.
fn request_thumbs(view: &SettingsView, scale: f32, tx: &Sender<Msg>) {
    let (w, h) = SettingsView::thumb_size();
    let px = |v: u32| mimshel_render::to_px(v, scale);
    let missing: Vec<String> = view
        .wallpapers()
        .into_iter()
        .filter(|w| !view.has_thumb(w))
        .collect();
    let (pw, ph) = (px(w), px(h));
    let tx = tx.clone();
    std::thread::spawn(move || {
        for value in missing {
            if let Some(thumb) = crate::desktop_wallpaper::thumb(&value, pw, ph) {
                let _ = tx.send(Msg::Thumb(value, thumb));
            }
        }
    });
}

/// What the pages offer on this machine.
fn env(config: &mimshel_core::config::Config, outputs: &[Output]) -> Env {
    let mut clocks: Vec<String> = CLOCKS.iter().map(|s| s.to_string()).collect();
    if !clocks.contains(&config.clock_format) {
        clocks.push(config.clock_format.clone());
    }
    let samples = clock_samples(&clocks, config.language);
    Env {
        gtk_themes: themes::gtk_themes(),
        icon_themes: themes::icon_themes(),
        cursor_themes: themes::cursor_themes(),
        clocks: clocks.into_iter().zip(samples).collect(),
        links: LINKS
            .iter()
            .filter(|l| l.3.first().is_some_and(|p| themes::installed(p)))
            .map(|l| l.0)
            .collect(),
        // Our own pages need xrandr and setxkbmap; without them the Xfce
        // dialogs stay.
        shortcuts: themes::installed("xfconf-query"),
        trackpad: false,
        system: themes::installed("xrandr") && themes::installed("setxkbmap"),
        monitors: system::monitors(outputs),
        layouts: mimshel_setup::keyboards::available_layouts(),
        switches: system::switches(config.language),
        devices: Default::default(),
    }
}

/// How each clock format looks now, in one run of `date`.
fn clock_samples(formats: &[String], lang: Language) -> Vec<String> {
    use mimshel_core::dates;
    let out = Command::new("date")
        .arg(dates::prepare(&format!("+{}", formats.join("\n"))))
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .unwrap_or_default();
    let out = dates::fill(&out, lang);
    let mut lines: Vec<String> = out.lines().map(|l| l.trim().to_string()).collect();
    lines.resize(formats.len(), String::new());
    lines
        .into_iter()
        .zip(formats)
        .map(|(sample, format)| {
            if sample.is_empty() {
                format.clone()
            } else {
                sample
            }
        })
        .collect()
}

/// `mimshel snapshot settings PAGE FILE.png`: the window as a picture.
pub fn snapshot(page: &str, file: &str) -> crate::platform::Result<()> {
    let config = load_config();
    let outputs = displays::outputs();
    let mut environment = env(&config, &outputs);
    if page == "trackpad" {
        environment.trackpad = Display::connect().is_ok_and(|d| d.trackpad_capable());
    }
    let mut values = mimshel_settings::values(&config);
    values.extend(system::values(
        &outputs,
        &mimshel_setup::keyboards::current(),
    ));
    let view_capable = environment.trackpad;
    let mut view = SettingsView::new(config.language, values, environment);
    if page == "shortcuts" {
        view.set_shortcuts(shortcuts::list(), None);
    }
    if page == "trackpad" {
        view.set_pad(mimshel_setup::trackpad::snapshot().1, view_capable, false);
    } else if page == "devices" {
        view.set_inventory(system::devices());
    }
    view.show_page(page);
    // The Status page as it is after the checks, not «Checking…».
    if page == "health" {
        view.set_health(Some(crate::setup::health()));
    }
    let mut fonts = Fonts::new(&config.font);
    let mut icons = Icons::new(&config.icon_theme);
    let (w, h) = SettingsView::thumb_size();
    let scale = mimshel_render::scale();
    for value in view
        .wallpapers()
        .into_iter()
        .filter(|_| page == "wallpaper")
    {
        let px = |v: u32| mimshel_render::to_px(v, scale);
        if let Some(thumb) = crate::desktop_wallpaper::thumb(&value, px(w), px(h)) {
            view.set_thumb(value, thumb);
        }
    }
    let frame = view.render(view::SIZE, &mut fonts, &mut icons);
    frame.save_png(file)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::PermissionsExt};

    #[test]
    fn trackpad_rejects_late_replies_and_coalesces_writes() {
        let (tx, rx) = mpsc::channel();
        let mut reader = SystemReader::new(tx, |id| Msg::Devices(id, Default::default()));
        reader.refresh();
        let Msg::Devices(first, _) = rx.recv_timeout(Duration::from_secs(3)).unwrap() else {
            panic!()
        };
        assert!(reader.current(first));
        reader.writing();
        reader.writing();
        reader.refresh();
        assert!(!reader.current(first));
        reader.written();
        assert_eq!(reader.id, first);
        reader.written();
        let Msg::Devices(last, _) = rx.recv_timeout(Duration::from_secs(3)).unwrap() else {
            panic!()
        };
        assert_eq!(last, first + 1);
        assert!(reader.current(last));
        assert!(!reader.current(first));
    }

    #[test]
    fn config_reader_reopens_the_file_and_ignores_outdated_replies() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("config.toml");
        let store = Store {
            path: path.clone(),
            good: None,
        };
        let replace = |motion| {
            let next = tmp.path().join("next");
            fs::write(&next, format!("[look]\nmotion = {motion}\n[lock]\n")).unwrap();
            fs::rename(next, &path).unwrap();
        };
        replace(true);
        let lock = fs::File::create(path.with_extension("toml.lock")).unwrap();
        lock.lock().unwrap();
        let (tx, rx) = mpsc::channel();
        assert!(store.preview().motion);
        let mut reader = ConfigReader::new(Some(store), tx);
        reader.refresh();
        assert!(rx.recv_timeout(Duration::from_millis(50)).is_err());
        replace(false);
        drop(lock);
        let read = || {
            let Msg::Config(id, cfg) = rx.recv_timeout(Duration::from_secs(5)).unwrap() else {
                panic!()
            };
            (id, cfg.motion)
        };
        let (id, motion) = read();
        assert!(!motion);
        let mut writes = PendingWrites::default();
        writes.start();
        assert!(!reader.current(id, &writes));
        writes.finish();
        reader.refresh();
        assert!(!reader.current(id, &writes));
        let (id, motion) = read();
        assert!(reader.current(id, &writes) && !motion);
        for value in [true, false, true] {
            replace(value);
            reader.poll();
            assert_eq!(read(), (id, value));
        }
    }

    #[test]
    fn settings_wait_for_all_writes_even_when_window_disappears() {
        const CHILD: &str = "MIMSHEL_TEST_DRAIN";
        if std::env::var_os(CHILD).is_none() {
            let tmp = tempfile::tempdir().unwrap();
            let status = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "settings_ui::tests::settings_wait_for_all_writes_even_when_window_disappears",
                ])
                .env_clear()
                .env(CHILD, "1")
                .env("XDG_SESSION_TYPE", "x11")
                .env("HOME", tmp.path())
                .env("MIMSHEL_CONFIG", tmp.path().join("settings.toml"))
                .current_dir(tmp.path())
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        assert_eq!(
            crate::ui::config_path().unwrap(),
            std::env::current_dir().unwrap().join("settings.toml")
        );
        let mut writes = PendingWrites::default();
        let (tx, rx) = mpsc::channel();
        let jobs = worker(tx);
        drop(rx);
        for value in ["allow", "off"] {
            jobs.send(Job::Set("terminal.osc52".into(), value.into()))
                .unwrap();
            writes.start();
        }
        writes.finish();
        assert_eq!(writes.count, 1);
        drop(jobs);
        writes.finish();
        assert_eq!(writes.count, 0);
        assert_eq!(load_config().osc52, mimshel_core::config::Osc52::Off);
    }

    #[test]
    fn a_lost_display_reply_reverts_and_keep_disarms_the_guard() {
        const CHILD: &str = "MIMSHEL_TEST_TRIAL";
        if std::env::var_os(CHILD).is_none() {
            let tmp = tempfile::tempdir().unwrap();
            let script = tmp.path().join("xrandr");
            fs::write(
                &script,
                r#"#!/bin/sh
if [ "$1" = --query ]; then
    echo "eDP-1 connected primary 1920x1080+0+0 (normal left inverted right x axis y axis)"
    echo "   1920x1080 60.00*+"
    echo "   1280x720 60.00"
else
    echo "$*" >> "$HOME/modes"
fi
"#,
            )
            .unwrap();
            fs::set_permissions(script, fs::Permissions::from_mode(0o700)).unwrap();
            let status = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "settings_ui::tests::a_lost_display_reply_reverts_and_keep_disarms_the_guard",
                ])
                .env_clear()
                .env(CHILD, "1")
                .env("XDG_SESSION_TYPE", "x11")
                .env("HOME", tmp.path())
                .env("PATH", tmp.path())
                .current_dir(tmp.path())
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }
        assert_eq!(std::env::var_os("PATH"), std::env::var_os("HOME"));
        assert!(
            fs::read_to_string("xrandr")
                .unwrap()
                .contains("$HOME/modes")
        );
        for keep in [false, true] {
            fs::write("modes", "").unwrap();
            let (tx, rx) = mpsc::channel();
            let jobs = worker(tx);
            jobs.send(Job::Set("display.eDP-1.mode".into(), "1280x720".into()))
                .unwrap();
            drop(jobs);
            if keep {
                let Msg::Tried(mut trial) = rx.recv_timeout(Duration::from_secs(5)).unwrap() else {
                    panic!("no display trial")
                };
                trial.0.take();
            }
            drop(rx);
            for _ in 0..250 {
                if keep
                    || fs::read_to_string("modes")
                        .unwrap()
                        .contains("--mode 1920x1080")
                {
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let log = fs::read_to_string("modes").unwrap();
            assert!(log.contains("--mode 1280x720"), "{log}");
            assert_eq!(log.contains("--mode 1920x1080"), !keep, "{log}");
        }
    }
}
