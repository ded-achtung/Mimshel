//! Проверка окон на собственном Xvfb: рабочий DISPLAY никогда не используется.
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use mimshel_x11::Display;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    AtomEnum, ConnectionExt, ImageFormat, ImageOrder, MapState, PropMode,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn check_preview_sources(d: &Display) -> Result<()> {
    use x11rb::protocol::xproto::{CreateWindowAux, WindowClass};
    let (conn, screen) = RustConnection::connect(None)?;
    let root = conn.setup().roots[screen].root;
    let create = |parent, x, width| -> Result<_> {
        let w = conn.generate_id()?;
        conn.create_window(
            0,
            w,
            parent,
            x,
            0,
            width,
            80,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new().background_pixel(0),
        )?
        .check()?;
        conn.map_window(w)?.check()?;
        Ok(w)
    };
    let frame = create(root, 10, 124)?;
    let win = create(frame, 2, 120)?;
    let adjacent = create(root, 132, 100)?;
    assert_eq!(mimshel_x11::compositing_active(), Some(false));
    assert_eq!(d.preview_sources(&[win, adjacent]), [win, adjacent]);
    let above = create(root, 100, 100)?;
    let all = [win, adjacent, above];
    assert_eq!(d.preview_sources(&all), [above]);
    let cm = conn
        .intern_atom(false, format!("_NET_WM_CM_S{screen}").as_bytes())?
        .reply()?
        .atom;
    conn.set_selection_owner(above, cm, x11rb::CURRENT_TIME)?
        .check()?;
    assert_eq!(mimshel_x11::compositing_active(), Some(true));
    assert_eq!(d.preview_sources(&all), all);
    conn.destroy_window(above)?.check()?;
    assert_eq!(mimshel_x11::compositing_active(), Some(false));
    assert_eq!(d.preview_sources(&[win]), [win]);
    conn.destroy_window(frame)?.check()?;
    conn.destroy_window(adjacent)?.check()?;
    Ok(())
}

fn check_fullscreen_launcher(d: &Display) -> Result<()> {
    use x11rb::protocol::xproto::{EventMask, GrabMode, GrabStatus};
    use x11rb::{CURRENT_TIME, NONE};
    let (other, screen) = RustConnection::connect(None)?;
    let root = other.setup().roots[screen].root;
    let popup = d.create_popup("test-launcher")?;
    popup.show_fullscreen(d)?;
    d.sync()?;
    let geometry = other.get_geometry(popup.id())?.reply()?;
    assert_eq!((geometry.width, geometry.height), d.screen_pixels());
    assert_eq!(other.query_pointer(root)?.reply()?.child, popup.id());
    // A core pointer grab blocks passive XI2 swipe grabs, even for the same
    // client. Check the actual server state before injecting any gesture.
    let pointer = || -> Result<GrabStatus> {
        let status = other
            .grab_pointer(
                false,
                root,
                EventMask::BUTTON_PRESS,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
                NONE,
                NONE,
                CURRENT_TIME,
            )?
            .reply()?
            .status;
        if status == GrabStatus::SUCCESS {
            other.ungrab_pointer(CURRENT_TIME)?.check()?;
        }
        Ok(status)
    };
    assert_eq!(pointer()?, GrabStatus::SUCCESS);
    assert_eq!(
        other
            .grab_keyboard(false, root, CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)?
            .reply()?
            .status,
        GrabStatus::ALREADY_GRABBED
    );
    popup.hide(d)?;
    popup.show(d, 10, 20, 200, 100)?;
    d.sync()?;
    assert_eq!(pointer()?, GrabStatus::ALREADY_GRABBED);
    popup.hide(d)?;
    d.sync()?;
    assert_eq!(pointer()?, GrabStatus::SUCCESS);
    Ok(())
}

fn check_desktop_requests(d: &Display) -> Result<()> {
    use x11rb::protocol::xproto::{ChangeWindowAttributesAux, EventMask};
    let (wm, screen) = RustConnection::connect(None)?;
    let root = wm.setup().roots[screen].root;
    let atom = wm
        .intern_atom(false, b"_NET_SHOWING_DESKTOP")?
        .reply()?
        .atom;
    wm.change_window_attributes(
        root,
        &ChangeWindowAttributesAux::new().event_mask(EventMask::SUBSTRUCTURE_NOTIFY),
    )?
    .check()?;
    for (showing, restore, expected) in [
        (0, false, Some(1)),
        (1, false, None),
        (1, true, Some(0)),
        (0, true, Some(1)),
    ] {
        wm.change_property32(
            PropMode::REPLACE,
            root,
            atom,
            AtomEnum::CARDINAL,
            &[showing],
        )?
        .check()?;
        d.show_desktop(restore)?;
        d.sync()?;
        wm.get_input_focus()?.reply()?;
        let mut requests = Vec::new();
        while let Some(event) = wm.poll_for_event()? {
            if let x11rb::protocol::Event::ClientMessage(ev) = event
                && ev.type_ == atom
            {
                requests.push(ev.data.as_data32()[0]);
            }
        }
        assert_eq!(requests, expected.as_slice());
    }
    wm.delete_property(root, atom)?.check()?;
    Ok(())
}

#[test]
#[ignore = "нужен Xvfb; CI запускает отдельно"]
fn isolated_x11_popup_and_dock() -> Result<()> {
    if std::env::var_os("MIMSHEL_TEST_PRIVATE_X11").is_none() {
        let xvfb = mimshel_core::names::env("TEST_XVFB").unwrap_or_else(|| "Xvfb".into());
        let mut server = Server(
            Command::new(xvfb)
                .args([
                    "-displayfd",
                    "1",
                    "-screen",
                    "0",
                    "800x600x24",
                    "-nolisten",
                    "tcp",
                    "-ac",
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .spawn()?,
        );
        let stdout = server.0.stdout.take().ok_or("нет stdout Xvfb")?;
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut display = String::new();
            let result = BufReader::new(stdout)
                .read_line(&mut display)
                .map(|_| display);
            let _ = tx.send(result);
        });
        let display: u32 = rx.recv_timeout(Duration::from_secs(5))??.trim().parse()?;
        // Проверяем оба пути передачи картинки — MIT-SHM и обычный PutImage.
        for no_shm in [false, true] {
            let mut child = Command::new("timeout");
            child
                .arg("20s")
                .arg(std::env::current_exe()?)
                .args([
                    "--ignored",
                    "--exact",
                    "isolated_x11_popup_and_dock",
                    "--nocapture",
                ])
                .env("DISPLAY", format!(":{display}"))
                .env("MIMSHEL_TEST_PRIVATE_X11", "1");
            if no_shm {
                child.env("MIMSHEL_NO_SHM", "1");
            } else {
                child.env_remove("MIMSHEL_NO_SHM");
            }
            assert!(child.status()?.success(), "X11, SHELL_NO_SHM={no_shm}");
        }
        return Ok(());
    }
    let d = Display::connect()?;
    // Check both 32-bit mask words, native pinch passthrough, passive
    // ownership and releasing grabs when gestures are disabled.
    let mut pad = mimshel_core::trackpad::Trackpad::default();
    d.watch_trackpad(&pad)?;
    pad.bindings[mimshel_core::trackpad::Gesture::Pinch as usize] =
        mimshel_core::trackpad::Action::Search;
    d.watch_trackpad(&pad)?;
    pad.enabled = false;
    d.watch_trackpad(&pad)?;
    let second = Display::connect()?;
    pad.enabled = true;
    second.watch_trackpad(&pad)?;
    drop(second);
    d.watch_trackpad(&mimshel_core::trackpad::Trackpad::default())?;
    check_preview_sources(&d)?;
    check_fullscreen_launcher(&d)?;
    check_desktop_requests(&d)?;
    let (observer, _) = RustConnection::connect(None)?;
    let popup = d.create_popup("integration-popup")?;
    // The last size is past the 2 MB from which a picture goes through
    // MIT-SHM: with small frames only, both runs took the plain PutImage
    // path and the shared-memory code was never run by any test.
    for (w, h) in [(320, 200), (160, 90), (780, 700)] {
        popup.show(&d, 10, 20, w, h)?;
        let mut frame =
            tiny_skia::Pixmap::new(u32::from(w), u32::from(h)).ok_or("пустая картинка")?;
        frame.fill(tiny_skia::Color::from_rgba8(0x11, 0x22, 0x33, 255));
        popup.present(&d, &frame)?;
        d.sync()?;
        let geometry = observer.get_geometry(popup.id())?.reply()?;
        assert_eq!(
            (geometry.x, geometry.y, geometry.width, geometry.height),
            (10, 20, w, h)
        );
        assert_eq!(
            observer
                .get_window_attributes(popup.id())?
                .reply()?
                .map_state,
            MapState::VIEWABLE
        );
        let image = observer
            .get_image(ImageFormat::Z_PIXMAP, popup.id(), 0, 0, 1, 1, u32::MAX)?
            .reply()?;
        let bytes: [u8; 4] = image.data[..4].try_into()?;
        let pixel = if observer.setup().image_byte_order == ImageOrder::LSB_FIRST {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        };
        assert_eq!(pixel & 0xffffff, 0x112233);
        // Reading back takes the shared-memory path too (when it is on).
        let shot = d.capture_screen()?;
        assert_eq!((shot.width(), shot.height()), (800, 600));
        let at = shot.pixel(15, 25).ok_or("no pixel in the screen shot")?;
        assert_eq!((at.red(), at.green(), at.blue()), (0x11, 0x22, 0x33));
        popup.hide(&d)?;
        d.sync()?;
        assert_eq!(
            observer
                .get_window_attributes(popup.id())?
                .reply()?
                .map_state,
            MapState::UNMAPPED
        );
    }
    // Виртуальный X-сервер сообщает мониторы через RandR. Если расширение
    // доступно, все возвращённые прямоугольники должны иметь размер.
    let monitors = d.monitors();
    assert!(!monitors.is_empty(), "the screen is at least one monitor");
    assert!(monitors.iter().all(|&(_, _, w, h)| w > 0 && h > 0));
    let dock = d.create_dock("integration-dock")?;
    dock.set_geometry(&d, 0, 0, 800, 28)?;
    dock.set_strut_top(&d, 28, 0, 799)?;
    dock.show(&d)?;
    d.sync()?;
    let atom = observer
        .intern_atom(false, b"_NET_WM_STRUT_PARTIAL")?
        .reply()?
        .atom;
    let property = observer
        .get_property(false, dock.id(), atom, AtomEnum::CARDINAL, 0, 12)?
        .reply()?;
    assert_eq!(
        property
            .value32()
            .ok_or("неверный тип strut")?
            .collect::<Vec<_>>(),
        [0, 0, 28, 0, 0, 0, 0, 0, 0, 799, 0, 0]
    );
    // Оконный менеджер может сообщать разные рабочие области для нескольких
    // виртуальных столов. Читаем область активного рабочего стола.
    let work = observer.intern_atom(false, b"_NET_WORKAREA")?.reply()?.atom;
    let current = observer
        .intern_atom(false, b"_NET_CURRENT_DESKTOP")?
        .reply()?
        .atom;
    observer.change_property32(
        PropMode::REPLACE,
        d.root(),
        work,
        AtomEnum::CARDINAL,
        &[0, 28, 800, 572, 0, 28, 800, 472],
    )?;
    observer.change_property32(
        PropMode::REPLACE,
        d.root(),
        current,
        AtomEnum::CARDINAL,
        &[1],
    )?;
    // flush только отправляет запросы: сервер мог ещё не выполнить их, когда
    // придёт чтение по другому соединению. Ответ на запрос — значит, всё
    // отправленное раньше уже выполнено.
    observer.get_input_focus()?.reply()?;
    assert_eq!(d.workarea(), Some((0, 28, 800, 472)));
    assert_eq!(d.workspaces(), None);
    let count = observer
        .intern_atom(false, b"_NET_NUMBER_OF_DESKTOPS")?
        .reply()?
        .atom;
    for (n, expected) in [(4, Some((1, 4))), (1, None), (0, None)] {
        observer
            .change_property32(PropMode::REPLACE, d.root(), count, AtomEnum::CARDINAL, &[n])?
            .check()?;
        assert_eq!(d.workspaces(), expected);
    }
    Ok(())
}

/// Start a private Xvfb of `size` and run the test `name` again inside it
/// (with `MIMSHEL_TEST_PRIVATE_X11` set). `false` — we are the inner run.
fn outer_run(name: &str, size: &str) -> Result<bool> {
    if std::env::var_os("MIMSHEL_TEST_PRIVATE_X11").is_some() {
        return Ok(false);
    }
    let xvfb = mimshel_core::names::env("TEST_XVFB").unwrap_or_else(|| "Xvfb".into());
    let mut server = Server(
        Command::new(xvfb)
            .args([
                "-displayfd",
                "1",
                "-screen",
                "0",
                size,
                "-nolisten",
                "tcp",
                "-ac",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?,
    );
    let stdout = server.0.stdout.take().ok_or("нет stdout Xvfb")?;
    let mut line = String::new();
    BufReader::new(stdout).read_line(&mut line)?;
    let display: u32 = line.trim().parse()?;
    let status = Command::new("timeout")
        .arg("20s")
        .arg(std::env::current_exe()?)
        .args(["--ignored", "--exact", name, "--nocapture"])
        .env("DISPLAY", format!(":{display}"))
        .env("MIMSHEL_TEST_PRIVATE_X11", "1")
        .status()?;
    assert!(status.success(), "{name} on Xvfb");
    Ok(true)
}

#[test]
#[ignore = "нужен Xvfb; CI запускает отдельно"]
fn isolated_x11_primary_monitor() -> Result<()> {
    use x11rb::protocol::randr::{ConnectionExt as _, MonitorInfo};
    if outer_run("isolated_x11_primary_monitor", "3200x1080x24")? {
        return Ok(());
    }
    let d = std::sync::Arc::new(Display::connect()?);
    d.watch_root()?;
    let (observer, _) = RustConnection::connect(None)?;
    let root = d.root();
    // Events in a thread: the test waits for them with a deadline.
    let (events, seen) = mpsc::channel();
    {
        let d = std::sync::Arc::clone(&d);
        std::thread::spawn(move || {
            while let Ok(ev) = d.next_event() {
                if events.send(ev).is_err() {
                    break;
                }
            }
        });
    }
    let root_changed = || {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
            match seen.recv_timeout(left) {
                Ok(mimshel_x11::Event::Configure { window }) if window == root => return true,
                Ok(_) => {}
                Err(_) => return false,
            }
        }
        false
    };
    // A laptop screen on the left and an external one, marked primary, on
    // the right — as `xrandr --setmonitor` would describe them.
    let monitor = |name: &[u8], primary, x, w, h| -> Result<MonitorInfo> {
        Ok(MonitorInfo {
            name: observer.intern_atom(false, name)?.reply()?.atom,
            primary,
            automatic: false,
            x,
            y: 0,
            width: w,
            height: h,
            width_in_millimeters: 300,
            height_in_millimeters: 200,
            outputs: Vec::new(),
        })
    };
    observer.randr_set_monitor(root, monitor(b"LAPTOP", false, 0, 1280, 800)?)?;
    observer.randr_set_monitor(root, monitor(b"EXTERNAL", true, 1280, 1920, 1080)?)?;
    observer.get_input_focus()?.reply()?;
    assert_eq!(d.primary_area(), (1280, 0, 1920, 1080));
    while seen.try_recv().is_ok() {}
    // The primary mark moves to the laptop screen (the monitors are set up
    // anew, as a display change does): the screen size stays the same.
    for name in [&b"LAPTOP"[..], b"EXTERNAL"] {
        let atom = observer.intern_atom(false, name)?.reply()?.atom;
        observer.randr_delete_monitor(root, atom)?;
    }
    observer.randr_set_monitor(root, monitor(b"LAPTOP", true, 0, 1280, 800)?)?;
    observer.randr_set_monitor(root, monitor(b"EXTERNAL", false, 1280, 1920, 1080)?)?;
    observer.get_input_focus()?.reply()?;
    // Xvfb has no CRTCs: it reports a monitor change as ConfigureNotify of
    // the root. Real outputs also send RandR notifications, which
    // `watch_root` subscribes to; both reach the parts as this event.
    assert!(
        root_changed(),
        "a monitor change arrives as Configure of the root"
    );
    assert_eq!(d.primary_area(), (0, 0, 1280, 800));
    Ok(())
}

#[test]
#[ignore]
fn isolated_x11_own_windows_keep_their_events() -> Result<()> {
    use x11rb::protocol::xproto::EventMask;
    if outer_run("isolated_x11_own_windows_keep_their_events", "800x600x24")? {
        return Ok(());
    }
    // The service watches new windows; then it opens a folder window of its
    // own. Watching must not take that window's clicks and keys away (it
    // did: every folder window opened after the start ignored all input).
    let d = std::sync::Arc::new(Display::connect()?);
    d.watch_root()?;
    d.watch_new_windows()?;
    {
        let d = std::sync::Arc::clone(&d);
        std::thread::spawn(move || while d.next_event().is_ok() {});
    }
    let win = d.create_app_window("own-test", "Own", (300, 200), (100, 100))?;
    win.show(&d)?;
    d.sync()?;
    std::thread::sleep(Duration::from_millis(300));
    let (app, _) = RustConnection::connect(None)?;
    let masks = app
        .get_window_attributes(win.id())?
        .reply()?
        .all_event_masks;
    for wanted in [
        EventMask::BUTTON_PRESS,
        EventMask::KEY_PRESS,
        EventMask::EXPOSURE,
    ] {
        assert!(
            masks.contains(wanted),
            "{wanted:?} still selected: {masks:?}"
        );
    }
    assert!(
        d.undrawn_for(win.id()).is_none(),
        "own windows are not waited for"
    );
    Ok(())
}

#[test]
#[ignore = "нужен Xvfb; CI запускает отдельно"]
fn isolated_x11_new_window_first_draw() -> Result<()> {
    use x11rb::protocol::xproto::{
        ConfigureWindowAux, CreateGCAux, CreateWindowAux, Rectangle, WindowClass,
    };
    if outer_run("isolated_x11_new_window_first_draw", "800x600x24")? {
        return Ok(());
    }
    let (app, screen) = RustConnection::connect(None)?;
    let root = app.setup().roots[screen].root;
    // A window that existed before: it is not watched.
    let old = app.generate_id()?;
    app.create_window(
        0,
        old,
        root,
        0,
        0,
        100,
        100,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new(),
    )?;
    app.map_window(old)?;
    app.get_input_focus()?.reply()?;
    let d = std::sync::Arc::new(Display::connect()?);
    d.watch_root()?;
    d.watch_new_windows()?;
    let (events, seen) = mpsc::channel();
    {
        let d = std::sync::Arc::clone(&d);
        std::thread::spawn(move || {
            while let Ok(ev) = d.next_event() {
                if events.send(ev).is_err() {
                    break;
                }
            }
        });
    }
    // A program starting up: a window that draws nothing for now (no
    // background, like Chrome before its first frame).
    let window = app.generate_id()?;
    app.create_window(
        0,
        window,
        root,
        0,
        0,
        400,
        300,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new(),
    )?;
    app.map_window(window)?;
    app.get_input_focus()?.reply()?;
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    // Known once it is seen mapped (and still empty).
    while d.undrawn_over((100, 250, 500, 100)).is_none() && std::time::Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(
        d.undrawn_for(window).is_some(),
        "the new window waits for its first drawing"
    );
    // Something under it (a dock at the bottom) must wait too; something
    // beside it need not.
    assert!(d.undrawn_over((100, 250, 500, 100)).is_some());
    assert!(d.undrawn_over((420, 0, 100, 100)).is_none());
    // Moving some other window must not reach the parts (the root's
    // substructure events are only for catching new windows).
    app.configure_window(old, &ConfigureWindowAux::new().x(50))?;
    app.get_input_focus()?.reply()?;
    std::thread::sleep(Duration::from_millis(200));
    while let Ok(ev) = seen.try_recv() {
        assert!(
            !matches!(ev, mimshel_x11::Event::Configure { window: w } | mimshel_x11::Event::Mapped { window: w } if w == old),
            "root substructure events are dropped: {ev:?}"
        );
    }
    // The program draws: one Drawn, and the window is not waited for any more.
    let gc = app.generate_id()?;
    app.create_gc(gc, window, &CreateGCAux::new().foreground(0x336699))?;
    app.poly_fill_rectangle(
        window,
        gc,
        &[Rectangle {
            x: 0,
            y: 0,
            width: 400,
            height: 300,
        }],
    )?;
    app.get_input_focus()?.reply()?;
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    let mut drawn = false;
    while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
        match seen.recv_timeout(left) {
            Ok(mimshel_x11::Event::Drawn { window: w }) if w == window => {
                drawn = true;
                break;
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    assert!(drawn, "the first drawing arrives as Event::Drawn");
    assert!(d.undrawn_for(window).is_none());
    assert!(d.undrawn_over((100, 250, 500, 100)).is_none());
    Ok(())
}

/// A program dragging files onto our window, speaking XDND on its own
/// connection (as Thunar does).
struct Source {
    conn: RustConnection,
    window: u32,
    atoms: std::collections::HashMap<&'static str, u32>,
}

impl Source {
    fn new() -> Result<Source> {
        use x11rb::protocol::xproto::{CreateWindowAux, WindowClass};
        let (conn, screen) = RustConnection::connect(None)?;
        let root = conn.setup().roots[screen].root;
        let window = conn.generate_id()?;
        conn.create_window(
            0,
            window,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &CreateWindowAux::new(),
        )?;
        let mut atoms = std::collections::HashMap::new();
        for name in [
            "XdndEnter",
            "XdndPosition",
            "XdndDrop",
            "XdndStatus",
            "XdndFinished",
            "XdndSelection",
            "XdndActionCopy",
            "XdndActionMove",
            "text/uri-list",
        ] {
            atoms.insert(
                name,
                conn.intern_atom(false, name.as_bytes())?.reply()?.atom,
            );
        }
        conn.set_selection_owner(window, atoms["XdndSelection"], x11rb::CURRENT_TIME)?;
        conn.get_input_focus()?.reply()?;
        Ok(Source {
            conn,
            window,
            atoms,
        })
    }

    fn send(&self, to: u32, kind: &str, data: [u32; 5]) -> Result<()> {
        use x11rb::protocol::xproto::{ClientMessageEvent, EventMask};
        let ev = ClientMessageEvent::new(32, to, self.atoms[kind], data);
        self.conn.send_event(false, to, EventMask::NO_EVENT, ev)?;
        self.conn.flush()?;
        Ok(())
    }

    /// Enter, move to the root point `(x, y)` offering `action`, drop.
    fn drop_at(&self, to: u32, (x, y): (u32, u32), action: &str) -> Result<()> {
        let uri = self.atoms["text/uri-list"];
        self.send(to, "XdndEnter", [self.window, 5 << 24, uri, 0, 0])?;
        let at = (x << 16) | y;
        self.send(
            to,
            "XdndPosition",
            [self.window, 0, at, 0, self.atoms[action]],
        )?;
        self.send(to, "XdndDrop", [self.window, 0, 0, 0, 0])
    }

    /// Answer the target's request for the file list, as the owner of
    /// XdndSelection does; returns once one request was served.
    fn serve(&self, uris: &str, limit: Duration) -> Result<bool> {
        use x11rb::protocol::Event as X;
        use x11rb::protocol::xproto::{EventMask, SelectionNotifyEvent};
        let deadline = std::time::Instant::now() + limit;
        while std::time::Instant::now() < deadline {
            if let Some(X::SelectionRequest(req)) = self.conn.poll_for_event()? {
                self.conn.change_property8(
                    PropMode::REPLACE,
                    req.requestor,
                    req.property,
                    req.target,
                    uris.as_bytes(),
                )?;
                let notify = SelectionNotifyEvent {
                    response_type: x11rb::protocol::xproto::SELECTION_NOTIFY_EVENT,
                    sequence: 0,
                    time: req.time,
                    requestor: req.requestor,
                    selection: req.selection,
                    target: req.target,
                    property: req.property,
                };
                self.conn
                    .send_event(false, req.requestor, EventMask::NO_EVENT, notify)?;
                self.conn.flush()?;
                return Ok(true);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(false)
    }

    /// The `XdndFinished` the target sent back: (accepted, action).
    fn finished(&self, limit: Duration) -> Result<Option<(bool, u32)>> {
        use x11rb::protocol::Event as X;
        let deadline = std::time::Instant::now() + limit;
        while std::time::Instant::now() < deadline {
            match self.conn.poll_for_event()? {
                Some(X::ClientMessage(m)) if m.type_ == self.atoms["XdndFinished"] => {
                    let data = m.data.as_data32();
                    return Ok(Some((data[1] & 1 != 0, data[2])));
                }
                Some(_) => {}
                None => std::thread::sleep(Duration::from_millis(10)),
            }
        }
        Ok(None)
    }
}

#[test]
#[ignore = "нужен Xvfb; CI запускает отдельно"]
fn isolated_x11_drop_from_another_program() -> Result<()> {
    use mimshel_x11::Event;
    if outer_run("isolated_x11_drop_from_another_program", "800x600x24")? {
        return Ok(());
    }
    let d = std::sync::Arc::new(Display::connect()?);
    let target = d.create_popup("dnd-target")?;
    target.show(&d, 100, 50, 300, 200)?;
    d.enable_drop(target.id())?;
    d.sync()?;
    let (events, seen) = mpsc::channel();
    {
        let d = std::sync::Arc::clone(&d);
        std::thread::spawn(move || {
            while let Ok(ev) = d.next_event() {
                if events.send(ev).is_err() {
                    break;
                }
            }
        });
    }
    let dropped = || -> Option<(i16, i16, bool, u64)> {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
            match seen.recv_timeout(left) {
                Ok(Event::Dropped {
                    x,
                    y,
                    moving,
                    ticket,
                    ..
                }) => return Some((x, y, moving, ticket)),
                Ok(_) => {}
                Err(_) => return None,
            }
        }
        None
    };

    // 1. A normal drop: the point comes in window coordinates, the paths
    //    by ticket, and the source hears the result only at finish_drop.
    let source = Source::new()?;
    source.drop_at(target.id(), (140, 90), "XdndActionMove")?;
    assert!(source.serve(
        "file:///home/u/a.txt\r\nfile:///home/u/b%20c.txt\r\n",
        Duration::from_secs(3)
    )?);
    let (x, y, moving, ticket) = dropped().ok_or("no Dropped event")?;
    assert_eq!(
        (x, y),
        (40, 40),
        "root (140, 90) in the window at (100, 50)"
    );
    assert!(moving, "the source offered a move");
    assert_eq!(
        d.take_drop(ticket),
        [
            std::path::PathBuf::from("/home/u/a.txt"),
            std::path::PathBuf::from("/home/u/b c.txt")
        ]
    );
    assert_eq!(source.finished(Duration::from_millis(200))?, None);
    d.finish_drop(ticket, true);
    let (accepted, action) = source
        .finished(Duration::from_secs(3))?
        .ok_or("no XdndFinished")?;
    assert!(accepted);
    assert_eq!(action, source.atoms["XdndActionMove"]);

    // 2. A source that hangs after XdndDrop never hands over the list (one
    //    that dies is fine: the server answers for it). The next drop is
    //    refused while the first may still come, and accepted after the
    //    wait (it used to be refused until the service restarted).
    let hung = Source::new()?;
    hung.drop_at(target.id(), (140, 90), "XdndActionCopy")?;
    let next = Source::new()?;
    next.drop_at(target.id(), (150, 100), "XdndActionCopy")?;
    let (refused, _) = next
        .finished(Duration::from_secs(2))?
        .ok_or("the second drop gets an answer")?;
    assert!(!refused, "refused while the first drop may still come");
    std::thread::sleep(Duration::from_secs(5));
    next.drop_at(target.id(), (150, 100), "XdndActionCopy")?;
    assert!(next.serve("file:///tmp/x\r\n", Duration::from_secs(3))?);
    let (_, _, moving, ticket) = dropped().ok_or("a drop after the wait works")?;
    assert!(!moving);
    assert_eq!(d.take_drop(ticket), [std::path::PathBuf::from("/tmp/x")]);
    Ok(())
}

/// Our desktop over another program's desktop window (a video wallpaper
/// such as Wallpaper Animator) under a real xfwm4, which drops every
/// stacking request of a desktop-type window: the other one, mapped later,
/// lies above ours; a raise of ours does nothing; `remap` puts ours on top,
/// sticky again, and the program window in use keeps the keyboard focus.
/// Skipped without xfwm4.
#[test]
#[ignore = "нужны Xvfb и xfwm4; CI запускает отдельно"]
fn isolated_x11_desktop_over_foreign_wallpaper() -> Result<()> {
    use x11rb::protocol::xproto::{ConfigureWindowAux, CreateWindowAux, StackMode, WindowClass};
    let xfwm4 = mimshel_core::names::env("TEST_XFWM4").unwrap_or_else(|| "xfwm4".into());
    if std::env::var_os("MIMSHEL_TEST_PRIVATE_X11").is_none()
        && Command::new(&xfwm4).arg("--version").output().is_err()
    {
        eprintln!("no {}: skipped", xfwm4.to_string_lossy());
        return Ok(());
    }
    if outer_run("isolated_x11_desktop_over_foreign_wallpaper", "800x600x24")? {
        return Ok(());
    }
    let _wm = Server(
        Command::new(&xfwm4)
            .arg("--compositor=off")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let (other, screen) = RustConnection::connect(None)?;
    let root = other.setup().roots[screen].root;
    let atom = |name: &str| -> Result<u32> {
        Ok(other.intern_atom(false, name.as_bytes())?.reply()?.atom)
    };
    let until = |what: &str, mut ok: Box<dyn FnMut() -> Result<bool> + '_>| -> Result<()> {
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !ok()? {
            if std::time::Instant::now() > deadline {
                return Err(format!("timed out: {what}").into());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(())
    };
    let check = atom("_NET_SUPPORTING_WM_CHECK")?;
    until(
        "xfwm4 up",
        Box::new(|| {
            Ok(other
                .get_property(false, root, check, AtomEnum::WINDOW, 0, 1)?
                .reply()?
                .value32()
                .is_some_and(|mut v| v.next().is_some()))
        }),
    )?;

    let d = Display::connect()?;
    let desktop = d.create_desktop()?;
    desktop.show(&d)?;
    let ours = desktop.id();
    until(
        "ours managed",
        Box::new(|| Ok(d.foreign_desktops(ours).1.is_some())),
    )?;
    assert_eq!(d.foreign_desktops(ours), (false, Some(Vec::new())));

    // A program window in use: it keeps the keyboard focus throughout.
    let app = other.generate_id()?;
    other.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        app,
        root,
        100,
        100,
        300,
        200,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new(),
    )?;
    other.map_window(app)?;
    other.flush()?;
    until(
        "the program window focused",
        Box::new(|| Ok(other.get_input_focus()?.reply()?.focus == app)),
    )?;

    // Another program's wallpaper window, desktop-typed, mapped after ours.
    let wallpaper = other.generate_id()?;
    other.create_window(
        x11rb::COPY_DEPTH_FROM_PARENT,
        wallpaper,
        root,
        0,
        0,
        800,
        600,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new(),
    )?;
    other.change_property32(
        PropMode::REPLACE,
        wallpaper,
        atom("_NET_WM_WINDOW_TYPE")?,
        AtomEnum::ATOM,
        &[atom("_NET_WM_WINDOW_TYPE_DESKTOP")?],
    )?;
    other.map_window(wallpaper)?;
    other.flush()?;
    until(
        "the wallpaper over ours",
        Box::new(|| Ok(d.foreign_desktops(ours) == (true, Some(vec![wallpaper])))),
    )?;

    // What the desktop did before: ask to be raised. xfwm4 drops it.
    other.configure_window(
        ours,
        &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
    )?;
    other.get_input_focus()?.reply()?;
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(d.foreign_desktops(ours), (true, Some(vec![wallpaper])));

    desktop.remap(&d)?;
    until(
        "ours over the wallpaper",
        Box::new(|| Ok(d.foreign_desktops(ours) == (true, Some(Vec::new())))),
    )?;
    assert_eq!(other.get_input_focus()?.reply()?.focus, app);
    let state = atom("_NET_WM_STATE")?;
    let sticky = atom("_NET_WM_STATE_STICKY")?;
    until(
        "ours sticky again",
        Box::new(|| {
            Ok(other
                .get_property(false, ours, state, AtomEnum::ATOM, 0, 32)?
                .reply()?
                .value32()
                .is_some_and(|mut v| v.any(|a| a == sticky)))
        }),
    )?;

    // With the focus on ours (the desktop was clicked): the manager passes
    // it on when ours hides, and the desktop asks for it back once ours is
    // taken again.
    d.activate(ours)?;
    until(
        "ours focused",
        Box::new(|| Ok(other.get_input_focus()?.reply()?.focus == ours)),
    )?;
    other.unmap_window(wallpaper)?;
    other.map_window(wallpaper)?;
    other.flush()?;
    until(
        "the wallpaper over ours again",
        Box::new(|| Ok(d.foreign_desktops(ours) == (true, Some(vec![wallpaper])))),
    )?;
    desktop.remap(&d)?;
    until(
        "ours over the wallpaper again",
        Box::new(|| Ok(d.foreign_desktops(ours) == (true, Some(Vec::new())))),
    )?;
    d.activate(ours)?;
    until(
        "ours focused again",
        Box::new(|| Ok(other.get_input_focus()?.reply()?.focus == ours)),
    )?;
    Ok(())
}

/// A selection owner that hands its text over in pieces (INCR), as GTK
/// programs do above some 256 KB: the paste must be the whole text, not the
/// four bytes of the size.
#[test]
#[ignore = "нужен Xvfb; CI запускает отдельно"]
fn isolated_x11_big_clipboard_arrives_whole() -> Result<()> {
    use x11rb::protocol::Event as X;
    use x11rb::protocol::xproto::{
        ChangeWindowAttributesAux, CreateWindowAux, EventMask, Property, SelectionNotifyEvent,
        WindowClass,
    };
    if outer_run("isolated_x11_big_clipboard_arrives_whole", "800x600x24")? {
        return Ok(());
    }
    let text: String = (0..60_000).map(|i| format!("строка {i}\n")).collect();
    let owned = text.clone();
    let (ready_tx, ready_rx) = mpsc::channel();
    let owner = std::thread::spawn(move || -> Result<()> {
        let (conn, screen) = RustConnection::connect(None)?;
        let root = conn.setup().roots[screen].root;
        let window = conn.generate_id()?;
        conn.create_window(
            0,
            window,
            root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new(),
        )?;
        let atom = |name: &str| -> Result<u32> {
            Ok(conn.intern_atom(false, name.as_bytes())?.reply()?.atom)
        };
        let (clipboard, utf8, incr) = (atom("CLIPBOARD")?, atom("UTF8_STRING")?, atom("INCR")?);
        conn.set_selection_owner(window, clipboard, x11rb::CURRENT_TIME)?;
        conn.flush()?;
        conn.get_input_focus()?.reply()?;
        ready_tx.send(())?;
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        let mut left: Option<(u32, u32, &[u8])> = None;
        while std::time::Instant::now() < deadline {
            match conn.poll_for_event()? {
                Some(X::SelectionRequest(req)) => {
                    let ok = req.target == utf8;
                    if ok {
                        conn.change_window_attributes(
                            req.requestor,
                            &ChangeWindowAttributesAux::new()
                                .event_mask(EventMask::PROPERTY_CHANGE),
                        )?;
                        conn.change_property32(
                            PropMode::REPLACE,
                            req.requestor,
                            req.property,
                            incr,
                            &[owned.len() as u32],
                        )?;
                        left = Some((req.requestor, req.property, owned.as_bytes()));
                    }
                    let notify = SelectionNotifyEvent {
                        response_type: x11rb::protocol::xproto::SELECTION_NOTIFY_EVENT,
                        sequence: 0,
                        time: req.time,
                        requestor: req.requestor,
                        selection: req.selection,
                        target: req.target,
                        property: if ok { req.property } else { x11rb::NONE },
                    };
                    conn.send_event(false, req.requestor, EventMask::NO_EVENT, notify)?;
                    conn.flush()?;
                }
                // The reader took a piece: the next one, an empty one last.
                Some(X::PropertyNotify(e)) if e.state == Property::DELETE => {
                    if let Some((requestor, property, rest)) = left
                        && e.window == requestor
                        && e.atom == property
                    {
                        let (piece, rest_after) = rest.split_at(rest.len().min(100_000));

                        conn.change_property8(PropMode::REPLACE, requestor, property, utf8, piece)?;
                        // A round trip: the server has taken the piece
                        // before this client may leave.
                        conn.get_input_focus()?.reply()?;
                        if piece.is_empty() {
                            return Ok(());
                        }
                        left = Some((requestor, property, rest_after));
                    }
                }
                Some(_) => {}
                None => std::thread::sleep(Duration::from_millis(2)),
            }
        }
        Err("nobody took the whole selection".into())
    });
    ready_rx.recv_timeout(Duration::from_secs(5))?;
    let pasted = mimshel_x11::clipboard_text(false).ok_or("no text from the clipboard")?;
    assert_eq!(pasted.len(), text.len());
    assert!(pasted == text, "the pasted text differs");
    owner.join().map_err(|_| "the owner thread panicked")??;
    Ok(())
}

#[test]
#[ignore = "requires Xvfb, run with the other isolated X11 tests"]
fn isolated_x11_png_clipboard() -> Result<()> {
    use x11rb::protocol::Event as X;
    use x11rb::protocol::xproto::{CreateWindowAux, EventMask, Property, WindowClass};
    use x11rb::{CURRENT_TIME, NONE};
    if outer_run("isolated_x11_png_clipboard", "800x600x24")? {
        return Ok(());
    }
    let (conn, screen) = RustConnection::connect(None)?;
    let w = conn.generate_id()?;
    conn.create_window(
        0,
        w,
        conn.setup().roots[screen].root,
        0,
        0,
        1,
        1,
        0,
        WindowClass::INPUT_ONLY,
        0,
        &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
    )?;
    let atom = |name: &[u8]| -> Result<u32> { Ok(conn.intern_atom(false, name)?.reply()?.atom) };
    let clip = atom(b"CLIPBOARD")?;
    let png = atom(b"image/png")?;
    let incr = atom(b"INCR")?;
    let into = atom(b"TEST_PNG")?;
    let targets = atom(b"TARGETS")?;
    let list = atom(b"text/uri-list")?;
    for len in [337, 900_001] {
        let original: Vec<u8> = (0..len).map(|i| (i % 251) as u8).collect();
        let bytes = original.clone();
        let (tx, rx) = mpsc::channel();
        let file = std::path::PathBuf::from("/tmp/Снимок #1 со знаком %.png");
        let path = file.clone();
        let owner = std::thread::spawn(move || {
            mimshel_x11::serve_png(bytes, |_| Some(path.clone()), || Ok(tx.send(())?))
        });
        rx.recv_timeout(Duration::from_secs(3))?;
        // Browsers query the advertised types before asking for a value.
        for target in [targets, list] {
            conn.convert_selection(w, clip, target, into, CURRENT_TIME)?;
            conn.flush()?;
            loop {
                if let X::SelectionNotify(e) = conn.wait_for_event()? {
                    assert_eq!((e.property, e.target), (into, target));
                    break;
                }
            }
            let reply = conn
                .get_property(true, w, into, AtomEnum::ANY, 0, u32::MAX)?
                .reply()?;
            if target == targets {
                let offered: Vec<_> = reply
                    .value32()
                    .ok_or("missing clipboard formats")?
                    .collect();
                for format in [
                    png,
                    list,
                    atom(b"x-special/gnome-copied-files")?,
                    atom(b"UTF8_STRING")?,
                    atom(b"text/plain")?,
                ] {
                    assert!(offered.contains(&format));
                }
            } else {
                assert_eq!(reply.type_, list);
                assert_eq!(
                    reply.value,
                    mimshel_core::uri::uri_list(std::slice::from_ref(&file)).as_bytes()
                );
            }
        }
        for _ in 0..2 {
            assert_eq!(
                mimshel_x11::clipboard_files(),
                Some((false, vec![file.clone()]))
            );
            assert_eq!(
                mimshel_x11::clipboard_text(false),
                Some(mimshel_core::uri::file_uri(&file))
            );
            conn.convert_selection(w, clip, png, into, CURRENT_TIME)?;
            conn.flush()?;
            loop {
                if let X::SelectionNotify(e) = conn.wait_for_event()? {
                    assert_eq!(e.property, into);
                    break;
                }
            }
            let mut out = Vec::new();
            let mut parts = false;
            loop {
                let part = conn
                    .get_property(true, w, into, AtomEnum::ANY, 0, u32::MAX)?
                    .reply()?;
                if part.type_ == incr {
                    parts = true
                } else {
                    assert_eq!(part.type_, png);
                    out.extend_from_slice(&part.value);
                    if !parts || part.value.is_empty() {
                        break;
                    }
                }
                loop {
                    if let X::PropertyNotify(e) = conn.wait_for_event()?
                        && e.atom == into
                        && e.state == Property::NEW_VALUE
                    {
                        break;
                    }
                }
            }
            assert_eq!(parts, len > 262144);
            assert!(out == original);
        }
        conn.set_selection_owner(NONE, clip, CURRENT_TIME)?
            .check()?;
        owner.join().map_err(|_| "clipboard owner panicked")??;
    }
    Ok(())
}

/// A video must never replace a file icon or leave a stale composited frame.
#[test]
#[ignore = "requires Xvfb, run with the other isolated X11 tests"]
fn isolated_x11_video_behind_icons() -> Result<()> {
    if outer_run("isolated_x11_video_behind_icons", "800x600x24")? {
        return Ok(());
    }
    let display = Display::connect()?;
    let desktop = display.create_desktop()?;
    desktop.show(&display)?;
    let mut layer = tiny_skia::Pixmap::new(800, 600).unwrap();
    let mut icon = tiny_skia::Pixmap::new(20, 20).unwrap();
    icon.fill(tiny_skia::Color::from_rgba8(0, 255, 0, 255));
    let monitors = [(0, 0, 400, 600), (400, 0, 400, 600)];
    let read = |x: i16, y: i16| -> Result<u32> {
        display.sync()?;
        let (observer, _) = RustConnection::connect(None)?;
        let bytes = observer
            .get_image(ImageFormat::Z_PIXMAP, desktop.id(), x, y, 1, 1, u32::MAX)?
            .reply()?
            .data;
        Ok(u32::from_ne_bytes(bytes.try_into().unwrap()) & 0x00ff_ffff)
    };
    desktop.set_layer(&display, &layer, true)?;
    desktop.update(&display, &icon, 50, 50)?;
    for (bgra, color) in [([0, 0, 255, 255], 0xff0000), ([255, 0, 0, 255], 0x0000ff)] {
        desktop.present_movie(&display, &bgra.repeat(8), (4, 2), &monitors)?;
        assert_eq!(read(130, 100)?, color);
        assert_eq!(read(740, 550)?, color);
        assert_eq!(read(58, 54)?, 0x00ff00);
    }
    desktop.update(&display, &tiny_skia::Pixmap::new(20, 20).unwrap(), 50, 50)?;
    desktop.present_movie(&display, &[255, 0, 0, 255].repeat(8), (4, 2), &monitors)?;
    assert_eq!(read(58, 54)?, 0x0000ff);
    layer.fill(tiny_skia::Color::from_rgba8(41, 57, 79, 255));
    desktop.set_wallpaper(&display, &layer)?;
    assert_eq!(read(58, 54)?, 0x29394f);
    Ok(())
}

#[test]
#[ignore = "requires Xvfb"]
fn isolated_x11_lock_video_stays_opaque() -> Result<()> {
    if outer_run("isolated_x11_lock_video_stays_opaque", "800x600x24")? {
        return Ok(());
    }
    let d = Display::connect()?;
    let lock = d.create_popup("lock-screen")?;
    assert!(lock.show_lock(&d, 800, 600)?);
    let target = lock.lock_background();
    let (other, screen) = RustConnection::connect(None)?;
    let root = other.setup().roots[screen].root;
    let read = |x, y| -> Result<u32> {
        d.sync()?;
        let bytes = other
            .get_image(ImageFormat::Z_PIXMAP, lock.id(), x, y, 1, 1, u32::MAX)?
            .reply()?
            .data;
        Ok(u32::from_ne_bytes(bytes.try_into().unwrap()))
    };
    let cover = read(50, 50)?;
    assert_eq!(cover >> 24, 255);
    let stack = other.query_tree(root)?.reply()?.children;
    let mut overlay = tiny_skia::Pixmap::new(800, 600).unwrap();
    assert!(target.set_wallpaper(&d, &overlay).is_err());
    target.set_layer(&d, &overlay, true)?;
    let monitors = [(0, 0, 800, 600)];
    for (bgra, expected) in [([0, 0, 255, 255], 0xffff0000), ([0, 0, 0, 0], 0xff000000)] {
        target.present_movie(&d, &bgra.repeat(4), (2, 2), &monitors)?;
        assert_eq!(read(50, 50)?, expected);
    }
    overlay.pixels_mut()[50 * 800 + 50] =
        tiny_skia::PremultipliedColorU8::from_rgba(0, 255, 0, 255).unwrap();
    target.set_layer(&d, &overlay, true)?;
    let native = target.movie_layer((400, 300))?;
    assert_eq!(other.query_tree(native.id())?.reply()?.parent, lock.id());
    target.present_layer(&d, &native, &monitors)?;
    assert_eq!(read(50, 50)?, 0xff00ff00);
    assert_eq!(read(799, 599)? >> 24, 255);
    drop(native);
    other.clear_area(false, lock.id(), 0, 0, 0, 0)?.check()?;
    assert_eq!(read(50, 50)?, cover);
    assert_eq!(other.query_tree(root)?.reply()?.children, stack);
    assert!(lock.regrab(&d)?);
    Ok(())
}

#[test]
#[ignore = "requires Xvfb"]
fn isolated_x11_direct_video_layer() -> Result<()> {
    use x11rb::protocol::xproto::{CreateWindowAux, WindowClass};

    if outer_run("isolated_x11_direct_video_layer", "800x600x24")? {
        return Ok(());
    }
    let display = Display::connect()?;
    let desktop = display.create_desktop()?;
    desktop.show(&display)?;
    display.sync()?;
    let (other, screen) = RustConnection::connect(None)?;
    let root = other.setup().roots[screen].root;
    let app = other.generate_id()?;
    other.create_window(
        0,
        app,
        root,
        320,
        100,
        400,
        300,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new().background_pixel(0xdeb834),
    )?;
    other.map_window(app)?.check()?;
    let stack = other.query_tree(root)?.reply()?.children;
    let layer = desktop.movie_layer((400, 300))?;
    let window = layer.id();
    let geom = other.get_geometry(window)?.reply()?;
    assert_eq!(other.query_tree(window)?.reply()?.parent, desktop.id());
    assert_eq!(
        (geom.x, geom.y, geom.width, geom.height),
        (-400, -300, 400, 300)
    );
    // Like a GL sink, paint in a child of the embedded target.
    let sink = other.generate_id()?;
    other.create_window(
        0,
        sink,
        window,
        0,
        0,
        400,
        300,
        0,
        WindowClass::INPUT_OUTPUT,
        0,
        &CreateWindowAux::new(),
    )?;
    other.map_window(sink)?.check()?;
    let image = tiny_skia::Pixmap::new(800, 600).unwrap();
    let mut icon = tiny_skia::Pixmap::new(20, 20).unwrap();
    icon.fill(tiny_skia::Color::from_rgba8(0, 255, 0, 255));
    let monitors = [(0, 0, 800, 600)];
    let read = |drawable, x, y| -> Result<u32> {
        display.sync()?;
        let data = other
            .get_image(ImageFormat::Z_PIXMAP, drawable, x, y, 1, 1, u32::MAX)?
            .reply()?
            .data;
        Ok(u32::from_ne_bytes(data.try_into().unwrap()) & 0x00ff_ffff)
    };
    desktop.set_layer(&display, &image, true)?;
    desktop.update(&display, &icon, 50, 50)?;
    for color in [0x992255, 0x223377, 0x775533] {
        other.change_window_attributes(
            sink,
            &x11rb::protocol::xproto::ChangeWindowAttributesAux::new().background_pixel(color),
        )?;
        other.clear_area(false, sink, 0, 0, 0, 0)?.check()?;
        if color != 0x992255 {
            while display.next_event()? != mimshel_x11::Event::MovieFrame {}
        }
        desktop.present_layer(&display, &layer, &monitors)?;
        assert_eq!(read(desktop.id(), 130, 100)?, color);
        assert_eq!(read(desktop.id(), 740, 550)?, color);
        assert_eq!(read(desktop.id(), 58, 54)?, 0x00ff00);
        assert_eq!(read(root, 450, 200)?, 0xdeb834);
        assert_eq!(other.query_tree(root)?.reply()?.children, stack);
    }
    desktop.update(&display, &tiny_skia::Pixmap::new(20, 20).unwrap(), 50, 50)?;
    desktop.present_layer(&display, &layer, &monitors)?;
    assert_eq!(read(desktop.id(), 58, 54)?, 0x775533);
    drop(layer);
    desktop.present_movie(
        &display,
        &[255, 0, 0, 255].repeat(400 * 300),
        (400, 300),
        &monitors,
    )?;
    assert_eq!(read(desktop.id(), 58, 54)?, 0x0000ff);
    assert_eq!(read(root, 450, 200)?, 0xdeb834);
    assert!(
        !other
            .query_tree(desktop.id())?
            .reply()?
            .children
            .contains(&window)
    );
    Ok(())
}
