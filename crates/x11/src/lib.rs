//! Связь с X-сервером: всплывающее окно с прозрачностью, вывод в него
//! картинки, захват клавиатуры и мыши, перевод нажатий в буквы с учётом
//! раскладки (us/ru) и регистра. Для дока — окна программ ([`windows`]) и
//! окно-док ([`dock`]).

mod app_window;
mod clipboard;
mod compositing;
mod desktop;
mod dnd;
mod dock;
mod keyboard;
mod movie_layer;
mod selection;
mod shm;
mod trackpad;
mod windows;

pub use app_window::AppWindow;
pub use clipboard::{clipboard_files, clipboard_text, copy_files, copy_text, serve_png};
pub use compositing::compositing_active;
pub use desktop::DesktopWindow;
pub use dock::DockWindow;
pub use mimshel_core::uri::percent_decode;
pub use mimshel_platform::DragTarget;
pub use movie_layer::MovieLayer;
pub use selection::SelectionRenderer;

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Duration;

pub use mimshel_platform::{Key, KeyPress};
pub use mimshel_render::Image;
use tiny_skia::Pixmap;
use x11rb::connection::{Connection, RequestConnection};
use x11rb::protocol::Event as XEvent;
use x11rb::protocol::xkb::ConnectionExt as _;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ColormapAlloc, ConfigureWindowAux, ConnectionExt as _,
    CreateGCAux, CreateWindowAux, EventMask, GrabMode, GrabStatus, ImageFormat, InputFocus,
    PropMode, StackMode, VisualClass, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;
use x11rb::{CURRENT_TIME, NONE};
use xkeysym::Keysym;

pub use mimshel_platform::{Error, Event, Property, Result};

/// Отдельное тихое соединение с X-сервером, чтобы узнать, когда он закроется
/// (выход из сеанса). Событий не просит — только ждёт обрыва.
pub struct ServerWatch(RustConnection);

impl ServerWatch {
    pub fn connect() -> Result<ServerWatch> {
        Ok(ServerWatch(RustConnection::connect(None)?.0))
    }

    /// Вернётся, когда соединение оборвётся.
    pub fn wait_closed(self) {
        while self.0.wait_for_event().is_ok() {}
    }
}

/// DPI из ресурсов X (`Xft.dpi`; его ставит xfsettingsd по настройке Xfce
/// «Внешний вид → Шрифты → DPI»). `None` — не задан или нет связи с X.
pub fn xft_dpi() -> Option<f32> {
    let (conn, screen) = RustConnection::connect(None).ok()?;
    let root = conn.setup().roots.get(screen)?.root;
    let reply = conn
        .get_property(
            false,
            root,
            AtomEnum::RESOURCE_MANAGER,
            AtomEnum::STRING,
            0,
            1 << 20,
        )
        .ok()?
        .reply()
        .ok()?;
    parse_dpi(&String::from_utf8_lossy(&reply.value))
}

fn parse_dpi(resources: &str) -> Option<f32> {
    resources.lines().find_map(|l| {
        let (name, value) = l.split_once(':')?;
        (name.trim() == "Xft.dpi")
            .then(|| value.trim().parse::<f32>().ok())
            .flatten()
            .filter(|d| *d > 0.0)
    })
}

/// Масштаб по DPI: 96 — 1, 144 — 1,5, 192 — 2 (с шагом 0,25).
pub fn scale_for_dpi(dpi: f32) -> f32 {
    ((dpi / 96.0) * 4.0).round().clamp(4.0, 12.0) / 4.0
}

x11rb::atom_manager! {
    /// Имена свойств EWMH/ICCCM, которые нужны оболочке.
    pub(crate) Atoms: AtomsCookie {
        UTF8_STRING,
        INCR,
        WM_PROTOCOLS,
        WM_DELETE_WINDOW,
        WM_STATE,
        WM_CHANGE_STATE,
        _NET_CLIENT_LIST,
        _NET_CLIENT_LIST_STACKING,
        _NET_ACTIVE_WINDOW,
        _NET_CLOSE_WINDOW,
        _NET_WM_PID,
        _NET_WM_NAME,
        _NET_WM_ICON,
        _NET_WM_DESKTOP,
        _NET_WM_STATE,
        _NET_WM_STATE_SKIP_TASKBAR,
        _NET_WM_STATE_HIDDEN,
        _NET_WM_STATE_FULLSCREEN,
        _NET_WM_STATE_MAXIMIZED_VERT,
        _NET_WM_STATE_MAXIMIZED_HORZ,
        _NET_WM_STATE_ABOVE,
        _NET_WM_STATE_STICKY,
        _NET_WM_WINDOW_TYPE,
        _NET_WM_WINDOW_TYPE_NORMAL,
        _NET_WM_WINDOW_TYPE_DIALOG,
        _NET_WM_WINDOW_TYPE_DOCK,
        _NET_WM_WINDOW_TYPE_DESKTOP,
        XdndAware,
        XdndEnter,
        XdndPosition,
        XdndStatus,
        XdndLeave,
        XdndDrop,
        XdndFinished,
        XdndSelection,
        XdndActionCopy,
        XdndActionMove,
        XdndActionList,
        TARGETS,
        TEXT_URI_LIST: b"text/uri-list",
        MIMSHEL_XDND,
        _MIMSHEL_TRACKPAD_TEST,
        _MIMSHEL_TRACKPAD_SAMPLE,
        _NET_WM_STATE_SKIP_PAGER,
        _NET_WM_STRUT,
        _NET_WM_STRUT_PARTIAL,
        _NET_WORKAREA,
        _NET_SHOWING_DESKTOP,
        _NET_CURRENT_DESKTOP,
        _NET_NUMBER_OF_DESKTOPS,
        _NET_FRAME_EXTENTS,
        _GTK_FRAME_EXTENTS,
    }
}

pub struct Display {
    pub(crate) conn: RustConnection,
    pub(crate) root: Window,
    pub(crate) atoms: Atoms,
    screen_size: (u16, u16),
    /// Вид пикселей с прозрачностью (32 бита) и палитра для него.
    pub(crate) visual: u32,
    pub(crate) colormap: u32,
    tracker: Mutex<trackpad::Tracker>,
    keymap: Mutex<Keymap>,
    /// Общая память для больших картинок (см. [`shm`]).
    shm: shm::Shm,
    /// Перетаскивание из других программ (XDND).
    drop: dnd::DropCell,
    /// The monitors as last passed on to the UI (`Display::monitors_changed`):
    /// RandR also sends events when nothing changed for us.
    monitors_seen: Mutex<Option<windows::MonitorState>>,
    /// New program windows that have not drawn yet. See
    /// `Display::watch_new_windows`.
    undrawn: Mutex<HashMap<u32, windows::Undrawn>>,
    /// `watch_new_windows` is on: the root's substructure events are ours
    /// only for that, the rest of them is dropped (`watch_stacking` keeps them).
    new_windows: AtomicBool,
    stacking: AtomicBool,
    recording: AtomicBool,
    movie_damage: AtomicU32,
    /// Масштаб (`mimshel_render::scale` при подключении): размеры окон и
    /// координаты мыши снаружи — в точках, серверу — в пикселях.
    scale: f32,
}

impl Display {
    /// Подключается к X-серверу из переменной DISPLAY.
    pub fn connect() -> Result<Display> {
        let (conn, screen_num) = RustConnection::connect(None)?;
        // Просим XKB: тогда в событиях клавиш есть номер раскладки (us/ru).
        conn.xkb_use_extension(1, 0)?.reply()?;
        conn.prefetch_maximum_request_bytes();

        let screen = &conn.setup().roots[screen_num];
        let root = screen.root;
        let screen_size = (screen.width_in_pixels, screen.height_in_pixels);
        let visual = screen
            .allowed_depths
            .iter()
            .filter(|d| d.depth == 32)
            .flat_map(|d| &d.visuals)
            .find(|v| v.class == VisualClass::TRUE_COLOR)
            .map(|v| v.visual_id)
            .ok_or("X-сервер не умеет окна с прозрачностью (нет 32-битного вида)")?;
        let colormap = conn.generate_id()?;
        conn.create_colormap(ColormapAlloc::NONE, colormap, root, visual)?;
        let keymap = Mutex::new(Keymap::load(&conn)?);
        let atoms = Atoms::new(&conn)?.reply()?;
        let shm = shm::Shm::new(&conn);

        Ok(Display {
            conn,
            root,
            atoms,
            screen_size,
            visual,
            colormap,
            tracker: Mutex::default(),
            keymap,
            shm,
            drop: dnd::DropCell::default(),
            monitors_seen: Mutex::new(None),
            undrawn: Mutex::new(HashMap::new()),
            new_windows: AtomicBool::new(false),
            stacking: AtomicBool::new(false),
            recording: AtomicBool::new(false),
            movie_damage: AtomicU32::new(0),
            scale: mimshel_render::scale(),
        })
    }

    /// Масштаб: сколько пикселей экрана в одной точке.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Размер экрана в точках (с округлением вверх — окна во весь экран его
    /// закрывают целиком).
    pub fn screen_size(&self) -> (u16, u16) {
        let (w, h) = self.screen_pixels();
        let pt = |v: u16| (f32::from(v) / self.scale).ceil() as u16;
        (pt(w), pt(h))
    }

    /// Размер экрана в пикселях. Спрашиваем каждый раз: в ВМ он меняется вместе
    /// с окном VirtualBox. Если сервер не ответил — размер при подключении.
    pub fn screen_pixels(&self) -> (u16, u16) {
        self.conn
            .get_geometry(self.root)
            .ok()
            .and_then(|c| c.reply().ok())
            .map_or(self.screen_size, |g| (g.width, g.height))
    }

    /// Длина в точках → в пикселях (как у холста `mimshel_render::Canvas`).
    pub fn px(&self, v: u32) -> u32 {
        mimshel_render::to_px(v, self.scale)
    }

    /// Координата в пикселях → в точках.
    pub(crate) fn pt(&self, v: i16) -> i16 {
        (f32::from(v) / self.scale).floor() as i16
    }

    /// Прямоугольник окна в точках → в пикселях: угол округляется, размер —
    /// как у холста той же ширины (картинка ляжет ровно). Край, вышедший за
    /// экран на долю точки (экран в точках округлён вверх), прижат к экрану.
    pub(crate) fn rect_px(&self, x: i32, y: i32, w: u32, h: u32) -> (i32, i32, u32, u32) {
        if self.scale == 1.0 {
            return (x, y, w, h);
        }
        let at = |v: i32| (v as f32 * self.scale).round() as i32;
        let (x, y, mut w, mut h) = (at(x), at(y), self.px(w), self.px(h));
        let (sw, sh) = self.screen_pixels();
        let snap = |pos: i32, len: &mut u32, screen: u16| {
            let over = pos + *len as i32 - i32::from(screen);
            if over > 0 && over <= self.scale.ceil() as i32 + 1 {
                *len -= over as u32;
            }
        };
        snap(x, &mut w, sw);
        snap(y, &mut h, sh);
        (x, y, w.max(1), h.max(1))
    }

    /// Создаёт скрытое всплывающее окно (без рамки, поверх остальных).
    pub fn create_popup(&self, name: &str) -> Result<Popup> {
        let window = self.conn.generate_id()?;
        let events = EventMask::KEY_PRESS
            | EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::POINTER_MOTION
            | EventMask::ENTER_WINDOW
            | EventMask::LEAVE_WINDOW
            | EventMask::EXPOSURE;
        self.conn.create_window(
            32,
            window,
            self.root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_OUTPUT,
            self.visual,
            &CreateWindowAux::new()
                .background_pixel(0)
                .border_pixel(0)
                .colormap(self.colormap)
                .override_redirect(1)
                .event_mask(events),
        )?;
        let class = format!("{name}\0{}\0", mimshel_core::names::CLASS);
        self.conn.change_property8(
            PropMode::REPLACE,
            window,
            AtomEnum::WM_CLASS,
            AtomEnum::STRING,
            class.as_bytes(),
        )?;
        let gc = self.conn.generate_id()?;
        self.conn.create_gc(gc, window, &CreateGCAux::new())?;
        self.conn.flush()?;
        Ok(Popup { window, gc })
    }

    /// Снимок всего экрана (как он виден сейчас, с окнами).
    pub fn capture_screen(&self) -> Result<Pixmap> {
        // In pixels: `screen_size` is in points, and at a scale above 1 the
        // shot was only the top-left part of the screen, then stretched.
        let (w, h) = self.screen_pixels();
        let mut data = match self.shm_get(self.root, w, h) {
            Some(Some(data)) => data,
            Some(None) => return Err("снимок экрана не получился".into()),
            None => {
                let reply = self
                    .conn
                    .get_image(ImageFormat::Z_PIXMAP, self.root, 0, 0, w, h, !0)?
                    .reply()?;
                if reply.data.len() != usize::from(w) * usize::from(h) * 4 {
                    return Err(format!(
                        "неожиданный формат снимка экрана (глубина {})",
                        reply.depth
                    )
                    .into());
                }
                reply.data
            }
        };
        // X отдаёт BGRX, картинке нужен RGBA без прозрачности.
        for px in data.as_chunks_mut::<4>().0 {
            px.swap(0, 2);
            px[3] = 255;
        }
        let size = tiny_skia::IntSize::from_wh(u32::from(w), u32::from(h)).ok_or("пустой экран")?;
        Pixmap::from_vec(data, size).ok_or_else(|| "не удалось собрать снимок экрана".into())
    }

    /// Дожидается, пока сервер выполнит все отправленные запросы.
    pub fn sync(&self) -> Result<()> {
        self.conn.get_input_focus()?.reply()?;
        Ok(())
    }

    /// A capture overlay needs ordinary keyboard focus. A grab here would
    /// prevent the lock screen from taking the keyboard.
    pub fn focus_overlay(&self, window: Window) -> Result<()> {
        self.refresh_keymap()?;
        self.conn
            .set_input_focus(InputFocus::POINTER_ROOT, window, CURRENT_TIME)?
            .check()?;
        Ok(())
    }

    /// X cursor font glyphs come in pairs (image, mask). The window keeps
    /// its own reference after the client-side resource is released.
    pub fn cursor(&self, window: Window, shape: mimshel_platform::Cursor) -> Result<()> {
        use mimshel_platform::Cursor;
        let glyph = match shape {
            Cursor::Default => {
                self.conn.change_window_attributes(
                    window,
                    &ChangeWindowAttributesAux::new().cursor(NONE),
                )?;
                self.conn.flush()?;
                return Ok(());
            }
            Cursor::Crosshair => 34,
            Cursor::Move => 52,
            Cursor::Horizontal => 108,
            Cursor::Vertical => 116,
            Cursor::DiagonalDown => 134,
            Cursor::DiagonalUp => 136,
        };
        let font = self.conn.generate_id()?;
        let id = self.conn.generate_id()?;
        self.conn.open_font(font, b"cursor")?;
        self.conn.create_glyph_cursor(
            id,
            font,
            font,
            glyph,
            glyph + 1,
            0,
            0,
            0,
            65535,
            65535,
            65535,
        )?;
        self.conn.close_font(font)?;
        self.conn
            .change_window_attributes(window, &ChangeWindowAttributesAux::new().cursor(id))?;
        self.conn.free_cursor(id)?;
        self.conn.flush()?;
        Ok(())
    }

    pub fn focused(&self, window: Window) -> Result<bool> {
        Ok(self.conn.get_input_focus()?.reply()?.focus == window)
    }

    pub fn viewable(&self, window: Window) -> bool {
        self.conn
            .get_window_attributes(window)
            .ok()
            .and_then(|c| c.reply().ok())
            .is_some_and(|a| a.map_state == x11rb::protocol::xproto::MapState::VIEWABLE)
    }

    /// Вернуть фокус активному окну (после экрана блокировки, который уводил
    /// фокус в корневое окно). Нет активного окна — фокус корню, но он
    /// следует за указателем.
    pub fn restore_focus(&self) -> Result<()> {
        let reply = self
            .conn
            .get_property(
                false,
                self.root,
                self.atoms._NET_ACTIVE_WINDOW,
                AtomEnum::WINDOW,
                0,
                1,
            )?
            .reply()?;
        let active = reply
            .value32()
            .and_then(|mut v| v.next())
            .filter(|&w| w != 0 && w != u32::MAX);
        self.conn.set_input_focus(
            InputFocus::POINTER_ROOT,
            active.unwrap_or(self.root),
            CURRENT_TIME,
        )?;
        self.conn.flush()?;
        Ok(())
    }

    /// Перечитывает таблицу клавиш. Смену раскладок (setxkbmap, настройки Xfce)
    /// сервер сообщает событиями XKB, а не `MappingNotify`, поэтому проще
    /// перечитывать при каждом открытии окна — это один короткий запрос.
    pub fn refresh_keymap(&self) -> Result<()> {
        let k = Keymap::load(&self.conn)?;
        *self.keymap.lock().unwrap_or_else(|p| p.into_inner()) = k;
        Ok(())
    }

    /// Ждёт следующее событие.
    pub fn next_event(&self) -> Result<Event> {
        let ev = self.conn.wait_for_event()?;
        Ok(self.translate(ev))
    }

    fn translate(&self, ev: XEvent) -> Event {
        match ev {
            XEvent::XinputHierarchy(e)
                if e.flags
                    .contains(x11rb::protocol::xinput::HierarchyMask::SLAVE_ADDED) =>
            {
                Event::InputDeviceAdded
            }
            XEvent::XinputHierarchy(_) => Event::InputDevicesChanged,
            XEvent::XinputGestureSwipeBegin(_)
            | XEvent::XinputGestureSwipeUpdate(_)
            | XEvent::XinputGestureSwipeEnd(_)
            | XEvent::XinputGesturePinchBegin(_)
            | XEvent::XinputGesturePinchUpdate(_)
            | XEvent::XinputGesturePinchEnd(_) => self.handle_gesture(ev),
            XEvent::FocusOut(e)
                if self.recording.load(std::sync::atomic::Ordering::Acquire)
                    && e.mode != x11rb::protocol::xproto::NotifyMode::GRAB
                    && e.mode != x11rb::protocol::xproto::NotifyMode::UNGRAB =>
            {
                Event::ShortcutFocusLost
            }
            XEvent::KeyPress(e) => {
                let state = u16::from(e.state);
                let keymap = self.keymap.lock().unwrap_or_else(|p| p.into_inner());
                let key = keymap.key(e.detail, state);
                let press = KeyPress {
                    key,
                    shift: state & 0x1 != 0,
                    ctrl: state & 0x4 != 0,
                    alt: state & 0x8 != 0,
                    logo: state & 0x40 != 0,
                };
                if self.recording.load(std::sync::atomic::Ordering::Acquire) {
                    // Resolve before Shift and group selection, so Ctrl+Shift+1
                    // and a Russian layout both name the physical base key.
                    let symbol = Keysym::new(keymap.keysym(e.detail, 0).0)
                        .name()
                        .unwrap_or("");
                    return Event::Shortcut { press, symbol };
                }
                if mimshel_core::names::flag("DEBUG_KEYS") {
                    let (sym, _) = keymap.keysym(e.detail, state);
                    eprintln!(
                        "клавиша: код {} состояние {state:#06x} раскладка {} символ {sym:#x} → {key:?}",
                        e.detail,
                        (state >> 13) & 0x3
                    );
                }
                Event::Key(press)
            }
            XEvent::ButtonPress(e) => Event::Button {
                window: e.event,
                x: self.pt(e.event_x),
                y: self.pt(e.event_y),
                button: e.detail,
            },
            XEvent::ButtonRelease(e) => Event::Release {
                window: e.event,
                x: self.pt(e.event_x),
                y: self.pt(e.event_y),
                button: e.detail,
            },
            XEvent::MotionNotify(e) => Event::Motion {
                window: e.event,
                x: self.pt(e.event_x),
                y: self.pt(e.event_y),
            },
            XEvent::EnterNotify(e) => Event::Enter {
                window: e.event,
                x: self.pt(e.event_x),
                y: self.pt(e.event_y),
            },
            XEvent::LeaveNotify(e) => Event::Leave { window: e.event },
            XEvent::Expose(e) if e.count == 0 => Event::Expose { window: e.window },
            XEvent::PropertyNotify(e) => {
                let a = &self.atoms;
                let what = match e.atom {
                    x if x == a._NET_CLIENT_LIST || x == a._NET_CLIENT_LIST_STACKING => {
                        Property::ClientList
                    }
                    x if x == a._NET_ACTIVE_WINDOW => Property::ActiveWindow,
                    x if x == a._NET_WORKAREA => Property::WorkArea,
                    x if x == a._NET_CURRENT_DESKTOP || x == a._NET_NUMBER_OF_DESKTOPS => {
                        Property::Workspace
                    }
                    x if x == a._NET_WM_STATE || x == a.WM_STATE => Property::State,
                    x if x == a._NET_WM_NAME || x == u32::from(AtomEnum::WM_NAME) => {
                        Property::Title
                    }
                    x if x == a._NET_WM_ICON => Property::Icon,
                    x if x == u32::from(AtomEnum::WM_CLASS) => Property::Class,
                    _ => Property::Other,
                };
                Event::Property {
                    window: e.window,
                    what,
                }
            }
            // A program window created on the root: wait for its first drawing.
            XEvent::CreateNotify(e) => {
                if e.parent == self.root && !e.override_redirect {
                    self.track_new_window(e.window);
                }
                Event::Other
            }
            XEvent::DamageNotify(e)
                if e.damage != 0 && self.movie_damage.load(Ordering::Acquire) == e.damage =>
            {
                Event::MovieFrame
            }
            XEvent::DamageNotify(e) => match self.damaged(e.damage) {
                Some(window) => Event::Drawn { window },
                None => Event::Other,
            },
            // A watched new window appeared: is what it shows its own yet?
            // (Its own map, or the root's substructure one: without a window
            // manager the window can be mapped before we watch it.)
            XEvent::MapNotify(e)
                if (e.event == e.window || e.event == self.root) && self.is_undrawn(e.window) =>
            {
                match self.mapped(e.window) {
                    true => Event::Drawn { window: e.window },
                    false => Event::Other,
                }
            }
            // The root's substructure events that came only with
            // `watch_new_windows` (every top-level window moving): not ours.
            XEvent::ConfigureNotify(e) if self.substructure_only(e.event, e.window) => Event::Other,
            XEvent::MapNotify(e) if self.substructure_only(e.event, e.window) => Event::Other,
            XEvent::DestroyNotify(e) if self.substructure_only(e.event, e.window) => {
                self.forget_new_window(e.window);
                Event::Other
            }
            XEvent::ConfigureNotify(e) => Event::Configure { window: e.window },
            // Monitors changed (see `Display::watch_root`) — only if they really
            // did: a program that queries the outputs (Chrome at startup) makes
            // the server send RandR events with nothing changed, and each one
            // re-placed the dock and redrew the menu bar and the desktop over
            // the program's not yet drawn window — stripes of stale picture.
            XEvent::RandrScreenChangeNotify(_) | XEvent::RandrNotify(_) => {
                if self.monitors_changed() {
                    Event::Configure { window: self.root }
                } else {
                    Event::Other
                }
            }
            // Окно уничтожили снаружи (не через «закрыть») — забыть его.
            XEvent::DestroyNotify(e) => {
                // A window destroyed before it drew (reported on the window
                // itself once the window manager has reparented it).
                self.forget_new_window(e.window);
                Event::Close { window: e.window }
            }
            XEvent::MapNotify(e) => Event::Mapped { window: e.window },
            XEvent::ClientMessage(e)
                if e.type_ == self.atoms.WM_PROTOCOLS
                    && e.data.as_data32()[0] == self.atoms.WM_DELETE_WINDOW =>
            {
                Event::Close { window: e.window }
            }
            XEvent::ClientMessage(e)
                if e.type_ == self.atoms._MIMSHEL_TRACKPAD_SAMPLE && e.format == 32 =>
            {
                self.receive_sample(e.window, e.data.as_data32())
            }
            XEvent::ClientMessage(e) => self
                .dnd_message(e.window, e.type_, e.data.as_data32())
                .unwrap_or(Event::Other),
            XEvent::SelectionRequest(e) if e.selection == self.atoms.XdndSelection => {
                self.dnd_request(&e);
                Event::Other
            }
            XEvent::SelectionNotify(e)
                if e.property == self.atoms.MIMSHEL_XDND
                    || e.selection == self.atoms.XdndSelection =>
            {
                self.dnd_selection(e.requestor, e.property)
            }
            XEvent::XkbStateNotify(e) => Event::KeyboardGroup(u8::from(e.group)),
            XEvent::XkbNamesNotify(_) | XEvent::XkbNewKeyboardNotify(_) => Event::KeyboardLayouts,
            XEvent::MappingNotify(_) => {
                // Сменилась раскладка клавиатуры (например, setxkbmap) —
                // перечитываем таблицу клавиш и сообщаем о новом наборе.
                if let Ok(k) = Keymap::load(&self.conn) {
                    *self.keymap.lock().unwrap_or_else(|p| p.into_inner()) = k;
                }
                Event::KeyboardLayouts
            }
            other => {
                if mimshel_core::names::flag("DEBUG_DOCK") {
                    eprintln!("X (не разобрано): {other:?}");
                }
                Event::Other
            }
        }
    }
}

/// Всплывающее окно.
pub struct Popup {
    window: Window,
    gc: u32,
}

/// Цвет окна блокировки до первого кадра: непрозрачный тёмный (ARGB).
const LOCK_BACKGROUND: u32 = 0xFF1C_1C20;

impl Popup {
    /// Full-screen launchers receive clicks on their own window. A core
    /// pointer grab here would swallow XI2 gestures before the root sees them.
    pub fn show_fullscreen(&self, d: &Display) -> Result<()> {
        let (w, h) = d.screen_size();
        self.show_with_keyboard(d, 0, 0, w, h)
    }

    fn show_with_keyboard(&self, d: &Display, x: i16, y: i16, w: u16, h: u16) -> Result<()> {
        d.refresh_keymap()?;
        self.show_passive(d, x, y, w, h)?;
        // The shortcut owner may still hold the keyboard until key release.
        for _ in 0..100 {
            let status = d
                .conn
                .grab_keyboard(
                    true,
                    self.window,
                    CURRENT_TIME,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                )?
                .reply()?
                .status;
            if status == GrabStatus::SUCCESS {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    }

    /// A smaller popup also needs clicks outside its bounds.
    pub fn show(&self, d: &Display, x: i16, y: i16, w: u16, h: u16) -> Result<()> {
        self.show_with_keyboard(d, x, y, w, h)?;
        let mask = EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION;
        d.conn
            .grab_pointer(
                true,
                self.window,
                mask,
                GrabMode::ASYNC,
                GrabMode::ASYNC,
                NONE,
                NONE,
                CURRENT_TIME,
            )?
            .reply()?;
        Ok(())
    }

    /// Показывает окно поверх остальных, не забирая клавиатуру и мышь
    /// (например, значок, который тащат из дока).
    pub fn show_passive(&self, d: &Display, x: i16, y: i16, w: u16, h: u16) -> Result<()> {
        self.set_geometry(d, x, y, w, h)?;
        d.conn.map_window(self.window)?;
        d.conn.configure_window(
            self.window,
            &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
        )?;
        d.conn.flush()?;
        Ok(())
    }

    /// Показывает окно на весь экран и забирает клавиатуру и мышь насовсем —
    /// для экрана блокировки. `false` — клавиатуру забрать не удалось: окно
    /// остаётся показанным, но ввод может перехватить кто-то другой (экран
    /// блокировки должен в этом случае выйти, чтобы сторож запустил его снова).
    pub fn show_lock(&self, d: &Display, w: u16, h: u16) -> Result<bool> {
        self.set_geometry(d, 0, 0, w, h)?;
        d.conn.change_gc(
            self.gc,
            &x11rb::protocol::xproto::ChangeGCAux::new().graphics_exposures(0),
        )?;
        // Непрозрачный тёмный фон окна: сервер закрашивает им окно сам в
        // момент показа. Иначе окно с прозрачностью до первого кадра программы
        // (а фон рисуется секунды) пустое — то есть прозрачное, и рабочий стол
        // с уведомлениями виден сквозь «заблокированный» экран.
        d.conn.change_window_attributes(
            self.window,
            &ChangeWindowAttributesAux::new().background_pixel(LOCK_BACKGROUND),
        )?;
        d.conn.map_window(self.window)?;
        d.conn.clear_area(false, self.window, 0, 0, 0, 0)?;
        d.conn.configure_window(
            self.window,
            &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
        )?;
        // Как i3lock: фокус — корневому окну, чтобы нажатия не уходили окнам
        // программ, даже если захват клавиатуры на мгновение пропадёт.
        d.conn
            .set_input_focus(InputFocus::NONE, d.root, CURRENT_TIME)?;
        d.conn.flush()?;
        self.regrab(d)
    }

    /// Поднять окно поверх всех.
    pub fn raise(&self, d: &Display) -> Result<()> {
        d.conn.configure_window(
            self.window,
            &ConfigureWindowAux::new().stack_mode(StackMode::ABOVE),
        )?;
        d.conn.flush()?;
        Ok(())
    }

    /// Проверить и вернуть себе захват клавиатуры. `true` — захват наш
    /// (уже был или только что забрали заново). Вызывается периодически:
    /// другая программа может снять захват, и экран блокировки обязан его
    /// вернуть (или уступить место новому — через сторожа).
    pub fn regrab(&self, d: &Display) -> Result<bool> {
        // Успех — только SUCCESS: повторный захват своим же соединением даёт
        // его же. ALREADY_GRABBED значит, что клавиатуру держит ДРУГАЯ
        // программа и нажатия уходят ей. Её захват может скоро кончиться
        // (меню, окно «Поиск») — несколько коротких попыток, дальше решает
        // вызывающий (экран блокировки повторит, не убирая окна).
        let mut keyboard = false;
        for _ in 0..5 {
            let status = d
                .conn
                .grab_keyboard(
                    false,
                    self.window,
                    CURRENT_TIME,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                )?
                .reply()?
                .status;
            if status == GrabStatus::SUCCESS {
                keyboard = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // Мышь — чтобы щелчки не уходили окнам, оказавшимся поверх.
        let mask = EventMask::BUTTON_PRESS | EventMask::BUTTON_RELEASE | EventMask::POINTER_MOTION;
        let mut pointer = false;
        for _ in 0..5 {
            let status = d
                .conn
                .grab_pointer(
                    false,
                    self.window,
                    mask,
                    GrabMode::ASYNC,
                    GrabMode::ASYNC,
                    NONE,
                    NONE,
                    CURRENT_TIME,
                )?
                .reply()?
                .status;
            if status == GrabStatus::SUCCESS {
                pointer = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Ok(keyboard && pointer)
    }

    /// Прячет окно, не трогая захват клавиатуры и мыши.
    pub fn hide_passive(&self, d: &Display) -> Result<()> {
        d.conn.unmap_window(self.window)?;
        d.conn.flush()?;
        Ok(())
    }

    /// Прячет окно и отпускает клавиатуру и мышь.
    pub fn hide(&self, d: &Display) -> Result<()> {
        d.conn.ungrab_keyboard(CURRENT_TIME)?;
        d.conn.ungrab_pointer(CURRENT_TIME)?;
        d.conn.unmap_window(self.window)?;
        d.conn.flush()?;
        Ok(())
    }

    /// Место и размер окна — в точках.
    pub fn set_geometry(&self, d: &Display, x: i16, y: i16, w: u16, h: u16) -> Result<()> {
        let (x, y, w, h) = d.rect_px(x.into(), y.into(), w.into(), h.into());
        d.conn.configure_window(
            self.window,
            &ConfigureWindowAux::new().x(x).y(y).width(w).height(h),
        )?;
        Ok(())
    }

    /// Send only the changed screen pixels of an existing popup.
    pub fn present_rect(
        &self,
        d: &Display,
        image: &impl Image,
        rect: (u32, u32, u32, u32),
    ) -> Result<()> {
        put_rect(d, self.window, self.gc, image.image(), rect)?;
        d.conn.flush()?;
        Ok(())
    }

    /// Выводит картинку в часть окна: левый верхний угол — в пикселе `x`, `y`
    /// (остальное в окне не меняется).
    pub fn present_at(&self, d: &Display, pixmap: &impl Image, x: i32, y: i32) -> Result<()> {
        put_at(d, self.window, self.gc, pixmap.image(), x, y)?;
        d.conn.flush()?;
        Ok(())
    }

    /// Выводит картинку (или холст) в окно (левый верхний угол к углу).
    pub fn present(&self, d: &Display, pixmap: &impl Image) -> Result<()> {
        put_pixmap(d, self.window, self.gc, pixmap.image())
    }

    pub fn id(&self) -> u32 {
        self.window
    }

    /// Окно не ловит мышь: указатель «видит» окна под ним. Нужно картинке,
    /// которую тащат, — иначе под указателем всегда она сама.
    pub fn pass_through(&self, d: &Display) -> Result<()> {
        use x11rb::protocol::shape::{self, ConnectionExt as _};
        d.conn.shape_rectangles(
            shape::SO::SET,
            shape::SK::INPUT,
            x11rb::protocol::xproto::ClipOrdering::UNSORTED,
            self.window,
            0,
            0,
            &[],
        )?;
        d.conn.flush()?;
        Ok(())
    }
}

/// Выводит картинку в 32-битное окно.
pub(crate) fn put_pixmap(d: &Display, window: Window, gc: u32, pixmap: &Pixmap) -> Result<()> {
    put_columns(d, window, gc, pixmap, 0, pixmap.width())
}

/// Выводит картинку в `drawable` (окно или картинку на сервере) левым
/// верхним углом в пиксель `x`, `y`. Полосами — у запроса к X есть предел.
pub(crate) fn put_at(
    d: &Display,
    drawable: u32,
    gc: u32,
    image: &Pixmap,
    x: i32,
    y: i32,
) -> Result<()> {
    let w = image.width() as usize;
    if w == 0 || image.height() == 0 {
        return Ok(());
    }
    let mut data = image.data().to_vec();
    // tiny-skia хранит RGBA, X-сервер ждёт BGRA.
    for px in data.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    put_bgra(d, drawable, gc, &data, w, x, y)
}

fn put_bgra(
    d: &Display,
    drawable: u32,
    gc: u32,
    data: &[u8],
    w: usize,
    x: i32,
    y: i32,
) -> Result<()> {
    let max_rows = (d.conn.maximum_request_bytes().saturating_sub(64) / (w * 4)).max(1);
    for (n, rows) in data.chunks(max_rows * w * 4).enumerate() {
        d.conn.put_image(
            ImageFormat::Z_PIXMAP,
            drawable,
            gc,
            w as u16,
            (rows.len() / (w * 4)) as u16,
            x as i16,
            (y + (n * max_rows) as i32) as i16,
            0,
            32,
            rows,
        )?;
    }
    Ok(())
}

/// The pixels `x0..x1` × `y0..y1` of `pixmap` into the same place of
/// `window` (the rest of the window keeps what it has): a frame where only
/// a hover highlight moved sends that much, not the whole window.
pub(crate) fn put_rect(
    d: &Display,
    window: Window,
    gc: u32,
    pixmap: &Pixmap,
    (x0, y0, x1, y1): (u32, u32, u32, u32),
) -> Result<()> {
    let (full, height) = (pixmap.width(), pixmap.height());
    let (x0, x1) = (x0.min(full) as usize, x1.min(full) as usize);
    let (y0, y1) = (y0.min(height) as usize, y1.min(height) as usize);
    let (w, full) = (x1.saturating_sub(x0), full as usize);
    if w == 0 || y1 <= y0 {
        return Ok(());
    }
    let src = pixmap.data();
    let mut data = Vec::with_capacity(w * (y1 - y0) * 4);
    for y in y0..y1 {
        data.extend_from_slice(&src[(y * full + x0) * 4..(y * full + x1) * 4]);
    }
    // tiny-skia хранит RGBA, X-сервер ждёт BGRA.
    for px in data.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let max = d.conn.maximum_request_bytes().saturating_sub(64);
    let rows = (max / (w * 4)).max(1);
    for (i, chunk) in data.chunks(rows * w * 4).enumerate() {
        d.conn.put_image(
            ImageFormat::Z_PIXMAP,
            window,
            gc,
            w as u16,
            (chunk.len() / (w * 4)) as u16,
            x0 as i16,
            (y0 + i * rows) as i16,
            0,
            32,
            chunk,
        )?;
    }
    Ok(())
}

/// Через общую память выводим только большие картинки: на маленьких
/// ожидание ответа сервера съедает выигрыш.
const SHM_MIN_BYTES: usize = 2 * 1024 * 1024;

/// Выводит столбцы `x0..x1` картинки в те же столбцы окна (остальное в окне
/// не меняется).
pub(crate) fn put_columns(
    d: &Display,
    window: Window,
    gc: u32,
    pixmap: &Pixmap,
    x0: u32,
    x1: u32,
) -> Result<()> {
    let (x0, x1) = (
        x0.min(pixmap.width()) as usize,
        x1.min(pixmap.width()) as usize,
    );
    let (full, h) = (pixmap.width() as usize, pixmap.height() as usize);
    let w = x1.saturating_sub(x0);
    if w == 0 || h == 0 {
        return Ok(());
    }
    // tiny-skia хранит RGBA, X-сервер ждёт BGRA.
    let src = pixmap.data();
    let mut data = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        data.extend_from_slice(&src[(y * full + x0) * 4..(y * full + x1) * 4]);
    }
    for px in data.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    if data.len() >= SHM_MIN_BYTES && d.shm_put(window, gc, (w as u16, h as u16), x0 as i16, &data)
    {
        return Ok(());
    }
    // Большую картинку отправляем полосами — у запроса к X есть предел размера.
    let max = d.conn.maximum_request_bytes().saturating_sub(64);
    let rows = (max / (w * 4)).clamp(1, h);
    for (i, chunk) in data.chunks(rows * w * 4).enumerate() {
        d.conn.put_image(
            ImageFormat::Z_PIXMAP,
            window,
            gc,
            w as u16,
            (chunk.len() / (w * 4)) as u16,
            x0 as i16,
            (i * rows) as i16,
            0,
            32,
            chunk,
        )?;
    }
    d.conn.flush()?;
    Ok(())
}

/// Таблица «код клавиши → символы» из X-сервера.
struct Keymap {
    min_code: u8,
    per_code: usize,
    syms: Vec<u32>,
    /// The modifier bit Num Lock sets (0 — the keyboard has none).
    num_lock: u16,
    /// The modifier bit of the third level (AltGr), 0 — none.
    level3: u16,
}

/// Keysyms looked for in the modifier table.
const NUM_LOCK: u32 = 0xff7f;
const LEVEL3_SHIFT: u32 = 0xfe03;
const MODE_SWITCH: u32 = 0xff7e;

/// Keypad keysyms (`KP_Space`…`KP_9`): chosen by Num Lock, not by Shift.
fn is_keypad(sym: u32) -> bool {
    (0xff80..=0xffbd).contains(&sym)
}

impl Keymap {
    fn load(conn: &RustConnection) -> Result<Keymap> {
        let setup = conn.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let reply = conn.get_keyboard_mapping(min, max - min + 1)?.reply()?;
        let mut map = Keymap {
            min_code: min,
            per_code: usize::from(reply.keysyms_per_keycode),
            syms: reply.keysyms,
            num_lock: 0,
            level3: 0,
        };
        // Which modifier bits Num Lock and AltGr are differs between
        // keyboards (usually Mod2 and Mod5): the server's table says.
        if let Ok(mods) = conn.get_modifier_mapping()?.reply() {
            let per_mod = usize::from(mods.keycodes_per_modifier()).max(1);
            map.set_modifiers(mods.keycodes.chunks(per_mod));
        }
        Ok(map)
    }

    /// All keysyms of one key.
    fn row(&self, code: u8) -> &[u32] {
        usize::from(code)
            .checked_sub(usize::from(self.min_code))
            .map(|i| i * self.per_code)
            .and_then(|start| self.syms.get(start..start + self.per_code))
            .unwrap_or(&[])
    }

    /// Find Num Lock and the third-level key among the eight modifiers'
    /// keys (`codes`: one list of key codes per modifier, Shift first).
    fn set_modifiers<'a>(&mut self, codes: impl Iterator<Item = &'a [u8]>) {
        for (bit, codes) in codes.take(8).enumerate() {
            let has = |sym: u32| {
                codes
                    .iter()
                    .any(|&code| code != 0 && self.row(code).contains(&sym))
            };
            let (num, third, mode) = (has(NUM_LOCK), has(LEVEL3_SHIFT), has(MODE_SWITCH));
            if num {
                self.num_lock = 1 << bit;
            }
            if third || (mode && self.level3 == 0) {
                self.level3 = 1 << bit;
            }
        }
    }

    /// The key's symbol for the layout, Shift, Num Lock and AltGr; `true` —
    /// the letter still has to be made capital (no separate symbol for
    /// Shift).
    ///
    /// The server's table has, for every key: layout 1 plain and with Shift,
    /// layout 2 plain and with Shift, then the third and fourth levels
    /// (AltGr, AltGr+Shift) of layout 1 and of layout 2. A third and fourth
    /// layout are not in this table: they type as the second.
    fn keysym(&self, code: u8, state: u16) -> (u32, bool) {
        let syms = self.row(code);
        let at = |i: usize| syms.get(i).copied().unwrap_or(0);
        let group = usize::from((state >> 13) & 0x3).min(1);
        let shift = state & 0x1 != 0;
        // AltGr: `@`, `{`, `€` on German, French, Spanish… layouts. Without
        // it they could not be typed — not in a password on the lock screen
        // either.
        if self.level3 != 0 && state & self.level3 != 0 {
            let (third, fourth) = (at(4 + group * 2), at(5 + group * 2));
            if shift && fourth != 0 {
                return (fourth, false);
            }
            if third != 0 {
                return (third, false);
            }
        }
        let (base, shifted) = match (at(group * 2), at(group * 2 + 1)) {
            (0, 0) => (at(0), at(1)),
            pair => pair,
        };
        // The number pad: with Num Lock on it types digits and Shift brings
        // the arrows back. Reading it by Shift alone turned «1» into End.
        if is_keypad(shifted) {
            let digits = (self.num_lock != 0 && state & self.num_lock != 0) != shift;
            return (if digits { shifted } else { base }, false);
        }
        if shift && shifted != 0 {
            (shifted, false)
        } else {
            // Нет отдельного символа для Shift — значит, нужна заглавная буква.
            (base, shift)
        }
    }

    fn key(&self, code: u8, state: u16) -> Key {
        let (sym, want_upper) = self.keysym(code, state);
        let caps = state & 0x2 != 0;
        if let Some(special) = mimshel_platform::special_key(sym) {
            return special;
        }
        match Keysym::new(sym).key_char() {
            Some(c) if !c.is_control() => {
                // Caps Lock меняет регистр букв (и наоборот при зажатом Shift).
                if c.is_alphabetic() && (want_upper != caps) {
                    Key::Char(swap_case(c))
                } else {
                    Key::Char(c)
                }
            }
            _ => Key::Other,
        }
    }
}

fn swap_case(c: char) -> char {
    if c.is_lowercase() {
        c.to_uppercase().next().unwrap_or(c)
    } else {
        c.to_lowercase().next().unwrap_or(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xkeysym::key;

    /// Две клавиши: «q/Q | й/Й» и «1/! | 1/!», плюс Enter.
    fn keymap() -> Keymap {
        Keymap {
            num_lock: 0,
            level3: 0,
            min_code: 8,
            per_code: 4,
            syms: vec![
                key::q,
                key::Q,
                key::Cyrillic_shorti,
                key::Cyrillic_SHORTI,
                key::_1,
                key::exclam,
                key::_1,
                key::exclam,
                key::Return,
                0,
                key::Return,
                0,
            ],
        }
    }

    const SHIFT: u16 = 0x1;
    const CAPS: u16 = 0x2;
    const RU: u16 = 1 << 13;

    #[test]
    fn layouts_and_case() {
        let k = keymap();
        assert_eq!(k.key(8, 0), Key::Char('q'));
        assert_eq!(k.key(8, SHIFT), Key::Char('Q'));
        assert_eq!(k.key(8, RU), Key::Char('й'));
        assert_eq!(k.key(8, RU | SHIFT), Key::Char('Й'));
        assert_eq!(k.key(8, RU | CAPS), Key::Char('Й'));
        assert_eq!(k.key(8, RU | CAPS | SHIFT), Key::Char('й'));
        // Caps Lock не трогает цифры.
        assert_eq!(k.key(9, CAPS), Key::Char('1'));
        assert_eq!(k.key(9, SHIFT), Key::Char('!'));
        assert_eq!(k.key(10, RU), Key::Return);
        assert_eq!(k.key(200, 0), Key::Other);
    }

    /// A number pad key, «q» with `@` on AltGr (as on a German keyboard),
    /// then the Num Lock and AltGr keys themselves.
    #[test]
    fn num_lock_and_alt_gr() {
        let mut k = Keymap {
            min_code: 8,
            per_code: 6,
            num_lock: 0,
            level3: 0,
            syms: vec![
                key::KP_End,
                key::KP_1,
                key::KP_End,
                key::KP_1,
                0,
                0,
                key::q,
                key::Q,
                key::q,
                key::Q,
                key::at,
                key::Greek_OMEGA,
                key::Num_Lock,
                0,
                key::Num_Lock,
                0,
                0,
                0,
                key::ISO_Level3_Shift,
                0,
                key::ISO_Level3_Shift,
                0,
                0,
                0,
            ],
        };
        // Shift, Lock, Control, Mod1, Mod2 (Num Lock), Mod3, Mod4, Mod5 (AltGr).
        let table: [&[u8]; 8] = [&[0], &[0], &[0], &[0], &[10], &[0], &[0], &[11]];
        k.set_modifiers(table.into_iter());
        assert_eq!((k.num_lock, k.level3), (0x10, 0x80));
        let (num, alt_gr) = (k.num_lock, k.level3);
        assert_eq!(k.key(8, 0), Key::End);
        assert_eq!(k.key(8, num), Key::Char('1'));
        assert_eq!(k.key(8, num | SHIFT), Key::End);
        assert_eq!(k.key(8, SHIFT), Key::Char('1'));
        assert_eq!(k.key(9, alt_gr), Key::Char('@'));
        assert_eq!(k.key(9, alt_gr | SHIFT), Key::Char('Ω'));
        // No third level on the key: AltGr changes nothing.
        assert_eq!(k.key(8, alt_gr | num), Key::Char('1'));
        // Caps Lock does not touch what AltGr gives.
        assert_eq!(k.key(9, 0), Key::Char('q'));
    }
}

#[cfg(test)]
mod dpi_tests {
    use super::*;

    #[test]
    fn dpi_from_resources_and_scale() {
        let r = "Xft.antialias:\t1\nXft.dpi:\t144\nXft.hinting:\t1\n";
        assert_eq!(parse_dpi(r), Some(144.0));
        assert_eq!(parse_dpi("Xft.antialias:\t1\n"), None);
        assert_eq!(scale_for_dpi(96.0), 1.0);
        assert_eq!(scale_for_dpi(144.0), 1.5);
        assert_eq!(scale_for_dpi(120.0), 1.25);
        assert_eq!(scale_for_dpi(110.0), 1.25);
        assert_eq!(scale_for_dpi(72.0), 1.0);
        assert_eq!(scale_for_dpi(192.0), 2.0);
    }
}
