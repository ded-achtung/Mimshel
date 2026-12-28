//! The Wayland backend of the shell's door (`apps/mimshel/src/platform.rs`):
//! the same events and windows the X11 backend gives, from a Wayland
//! compositor. Step 2.4 of `docs/compositor.md`: app windows (`xdg_toplevel`),
//! panels for the menu bar and the dock (`wlr-layer-shell`, top layer, with
//! reserved space), popups (overlay layer surfaces), all with shm buffers; the
//! keyboard with xkb layouts and key repeat, the pointer and the wheel.
//!
//! Threads: one thread waits in [`Display::next_event`] (it alone reads the
//! socket and dispatches); the others only send requests (present a picture,
//! set a title). Both sides share the state behind a mutex; the reader never
//! holds it while it waits.

mod dnd;
mod layouts;
mod toplevels;

pub use toplevels::SCREEN;

use std::collections::VecDeque;
use std::num::NonZeroU32;
use std::os::fd::OwnedFd;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use mimshel_platform::{Event, Key, KeyPress, Property, Result, WindowInfo};
use mimshel_render::Image;
use rustix::event::{EventfdFlags, PollFd, PollFlags, eventfd, poll};
use rustix::io::{read, retry_on_intr, write};
use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState, Region};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{
    KeyEvent, KeyboardHandler, Keysym, Modifiers, RepeatInfo,
};
use smithay_client_toolkit::seat::pointer::{PointerEvent, PointerEventKind, PointerHandler};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
    LayerSurfaceConfigure,
};
use smithay_client_toolkit::shell::xdg::XdgShell;
use smithay_client_toolkit::shell::xdg::window::{
    Window, WindowConfigure, WindowDecorations, WindowHandler,
};
use smithay_client_toolkit::shm::slot::{Buffer, SlotPool};
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{
    delegate_compositor, delegate_keyboard, delegate_layer, delegate_output, delegate_pointer,
    delegate_registry, delegate_seat, delegate_shm, delegate_xdg_shell, delegate_xdg_window,
    registry_handlers,
};
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface};
use wayland_client::{Connection, EventQueue, QueueHandle};

/// How often to look whether a drop has been read, while one is being read.
const DROP_LOOK: Duration = Duration::from_millis(20);

/// Linux input codes of the mouse buttons (`linux/input-event-codes.h`).
const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;
const BTN_SIDE: u32 = 0x113;
const BTN_EXTRA: u32 = 0x114;

/// The connection to a Wayland compositor.
pub struct Display {
    conn: Connection,
    qh: QueueHandle<State>,
    /// Only the thread in [`Display::next_event`] takes this (and at start).
    queue: Mutex<EventQueue<State>>,
    state: Mutex<State>,
    /// Local UI events can arrive while the reader is waiting on the Wayland socket.
    wake: OwnedFd,
    /// `MIMSHEL_DEBUG_WAYLAND=1`: print every event handed to the program.
    debug: bool,
}

/// An app window ([`Display::create_app_window`]), named by its id.
pub struct AppWindow {
    id: u32,
}

/// A strip at a screen edge ([`Display::create_panel`]): a top-layer surface.
pub struct Panel {
    id: u32,
}

/// The wallpaper and desktop icons ([`Display::create_background`]): a
/// background-layer surface over the whole screen, under every window.
pub struct Background {
    id: u32,
}

/// A popup ([`Display::create_popup`]): an overlay-layer surface placed by
/// its margins from the top left corner, mapped while shown.
pub struct Popup {
    id: u32,
}

enum Role {
    Window(Window),
    Layer(LayerSurface),
}

struct Win {
    id: u32,
    role: Role,
    /// Size in points (logical coordinates).
    size: (u32, u32),
    configured: bool,
    /// The last buffer shown, to update only a rectangle of it when the
    /// compositor has released it.
    buffer: Option<Buffer>,
    /// The desktop's background: it counts as the active window when it has
    /// the keyboard, as the desktop window does on X11.
    desktop: bool,
    /// Points this panel keeps for itself at the top and at the bottom of
    /// the screen.
    reserve: (u32, u32),
    /// Files may be dropped on it.
    drops: bool,
}

impl Win {
    fn surface(&self) -> &wl_surface::WlSurface {
        match &self.role {
            Role::Window(w) => w.wl_surface(),
            Role::Layer(l) => l.wl_surface(),
        }
    }

    fn commit(&self) {
        match &self.role {
            Role::Window(w) => w.commit(),
            Role::Layer(l) => l.commit(),
        }
    }

    fn layer(&self) -> Option<&LayerSurface> {
        match &self.role {
            Role::Layer(l) => Some(l),
            Role::Window(_) => None,
        }
    }
}

struct Held {
    key: KeyPress,
    code: u32,
    next: Instant,
}

struct State {
    registry: RegistryState,
    seats: SeatState,
    outputs: OutputState,
    compositor: CompositorState,
    xdg: XdgShell,
    /// `None` when the compositor has no layer shell (panels and popups
    /// cannot be made then).
    layers: Option<LayerShell>,
    shm: Shm,
    pool: Option<SlotPool>,
    windows: Vec<Win>,
    next_id: u32,
    events: VecDeque<Event>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    modifiers: Modifiers,
    focus: Option<u32>,
    /// Key repeat: (delay, interval); `None` — the compositor said no repeat.
    repeat: Option<(Duration, Duration)>,
    held: Option<Held>,
    /// Points to pixels, and the integer buffer scale used for surfaces.
    scale: f32,
    buffer_scale: i32,
    /// Other programs' windows.
    toplevels: toplevels::Toplevels,
    _frame: Option<mimshel_shell_protocol::client::mimshel_active_frame_v1::MimshelActiveFrameV1>,
    active_frame: Option<(i32, i32, u32, u32)>,
    /// Files dragged out of our windows and into them.
    dnd: dnd::Dnd,
    /// The keyboard's layouts and which one is active.
    layouts: layouts::Layouts,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Display {
    /// Connect to the compositor named by `WAYLAND_DISPLAY`.
    pub fn connect() -> Result<Self> {
        Self::on(Connection::connect_to_env()?)
    }

    /// Use a connection that is already open (the compositor's tests hand
    /// one over directly).
    pub fn connect_socket(socket: std::os::unix::net::UnixStream) -> Result<Self> {
        Self::on(Connection::from_socket(socket)?)
    }

    fn on(conn: Connection) -> Result<Self> {
        let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
        let qh = queue.handle();
        let scale = mimshel_render::scale();
        let mut state = State {
            registry: RegistryState::new(&globals),
            seats: SeatState::new(&globals, &qh),
            outputs: OutputState::new(&globals, &qh),
            compositor: CompositorState::bind(&globals, &qh)?,
            xdg: XdgShell::bind(&globals, &qh)?,
            layers: LayerShell::bind(&globals, &qh).ok(),
            shm: Shm::bind(&globals, &qh)?,
            pool: None,
            windows: Vec::new(),
            next_id: 1,
            events: VecDeque::new(),
            keyboard: None,
            pointer: None,
            modifiers: Modifiers::default(),
            focus: None,
            repeat: Some((Duration::from_millis(600), Duration::from_millis(40))),
            held: None,
            scale,
            // Fractional scales would need wp_viewporter; until then the
            // nearest whole number.
            buffer_scale: (scale.round() as i32).max(1),
            // Offered to the shell's own connection only; any other program
            // of ours (the terminal, the settings window) does not get it.
            toplevels: toplevels::Toplevels::new(globals.bind(&qh, 1..=3, ()).ok()),
            // Offered to the shell's own connection only.
            _frame: globals.bind(&qh, 1..=1, ()).ok(),
            active_frame: None,
            layouts: layouts::Layouts::new(globals.bind(&qh, 1..=1, ()).ok()),
            dnd: dnd::Dnd::new(
                smithay_client_toolkit::data_device_manager::DataDeviceManagerState::bind(
                    &globals, &qh,
                )
                .ok(),
            ),
        };
        // Seats and outputs announce themselves in the first roundtrips.
        queue.roundtrip(&mut state)?;
        queue.roundtrip(&mut state)?;
        Ok(Self {
            conn,
            qh,
            queue: Mutex::new(queue),
            wake: eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?,
            state: Mutex::new(state),
            debug: std::env::var_os("MIMSHEL_DEBUG_WAYLAND").is_some_and(|v| v == "1"),
        })
    }

    /// Wait for the next event. Reads the socket without holding the state,
    /// and makes key repeats while a key is held.
    pub fn next_event(&self) -> Result<Event> {
        let ev = self.wait_event()?;
        if self.debug {
            eprintln!("wayland: {ev:?}");
        }
        Ok(ev)
    }

    fn wait_event(&self) -> Result<Event> {
        loop {
            let timeout = {
                let mut state = lock(&self.state);
                // Drops that have been read on their own threads.
                let dropped = state.dnd.arrived();
                state.events.extend(dropped);
                if let Some(ev) = state.events.pop_front() {
                    return Ok(ev);
                }
                let wait = match state.repeat_due(Instant::now()) {
                    Ok(ev) => return Ok(ev),
                    Err(wait) => wait,
                };
                // Nothing on the connection says when a drop has been read:
                // look in again soon while one is.
                if state.dnd.busy() {
                    Some(wait.map_or(DROP_LOOK, |w| w.min(DROP_LOOK)))
                } else {
                    wait
                }
            };
            self.conn.flush()?;
            let mut queue = lock(&self.queue);
            if queue.dispatch_pending(&mut lock(&self.state))? > 0 {
                continue;
            }
            if let Some(guard) = queue.prepare_read() {
                let ready = {
                    let fd = guard.connection_fd();
                    let mut fds = [
                        PollFd::new(&fd, PollFlags::IN),
                        PollFd::new(&self.wake, PollFlags::IN),
                    ];
                    let ms = timeout.map_or(-1, |d| d.as_millis().min(i32::MAX as u128) as i32);
                    match poll(&mut fds, ms) {
                        Ok(_) => {
                            if fds[1].revents().contains(PollFlags::IN) {
                                retry_on_intr(|| read(&self.wake, &mut [0; 8]))?;
                            }
                            !fds[0].revents().is_empty()
                        }
                        Err(rustix::io::Errno::INTR) => false,
                        Err(e) => return Err(e.into()),
                    }
                };
                if ready {
                    guard.read()?;
                }
            }
            queue.dispatch_pending(&mut lock(&self.state))?;
        }
    }

    /// Points to pixels.
    pub fn scale(&self) -> f32 {
        lock(&self.state).scale
    }

    /// Points to pixels, rounded as the X11 backend does.
    pub fn px(&self, points: u32) -> u32 {
        mimshel_render::to_px(points, lock(&self.state).scale)
    }

    /// The first output's size in pixels (`(0, 0)` before it is known).
    pub fn screen_size(&self) -> (u16, u16) {
        let state = lock(&self.state);
        state
            .outputs
            .outputs()
            .find_map(|o| state.outputs.info(&o))
            .and_then(|info| info.modes.iter().find(|m| m.current).map(|m| m.dimensions))
            .map_or((0, 0), |(w, h)| {
                (
                    u16::try_from(w).unwrap_or(u16::MAX),
                    u16::try_from(h).unwrap_or(u16::MAX),
                )
            })
    }

    /// Send everything queued. (A full roundtrip would need the reading
    /// thread's queue.)
    pub fn sync(&self) -> Result<()> {
        self.conn.flush()?;
        Ok(())
    }

    /// The active window: our own app window when it has the keyboard —
    /// under the id its part knows it by — otherwise the window of another
    /// program that the compositor calls active. Our panels and popups never
    /// count, as on X11.
    pub fn active_window(&self) -> Option<u32> {
        let state = lock(&self.state);
        let own = state.focus.filter(|id| {
            state
                .windows
                .iter()
                .any(|w| w.id == *id && (w.desktop || matches!(w.role, Role::Window(_))))
        });
        own.or_else(|| state.toplevels.active())
    }

    /// Whether the compositor tells this connection about other programs'
    /// windows (it tells the shell only).
    pub fn sees_other_windows(&self) -> bool {
        lock(&self.state).toplevels.available()
    }

    /// Other programs' windows in the order they appeared. Our own app
    /// windows are among them, under other ids than their parts use.
    pub fn program_windows(&self) -> Vec<u32> {
        lock(&self.state).toplevels.ids()
    }

    /// Bounds of the active foreign window, delivered only to the shell.
    pub fn window_frame(&self, window: u32) -> Option<(i32, i32, u32, u32)> {
        let state = lock(&self.state);
        state
            .active_frame
            .filter(|_| state.toplevels.active() == Some(window))
    }

    pub fn window_info(&self, window: u32) -> Option<WindowInfo> {
        lock(&self.state).toplevels.info(window)
    }

    /// Bring a program's window forward and give it the keyboard.
    pub fn activate(&self, window: u32) -> Result<()> {
        {
            let state = lock(&self.state);
            if let Some(seat) = state.seats.seats().next() {
                state.toplevels.activate(window, &seat);
            }
        }
        self.conn.flush()?;
        Ok(())
    }

    pub fn minimize(&self, window: u32) -> Result<()> {
        lock(&self.state).toplevels.minimize(window);
        self.conn.flush()?;
        Ok(())
    }

    /// Ask a program's window to close, as its close button does.
    pub fn close(&self, window: u32) -> Result<()> {
        lock(&self.state).toplevels.close(window);
        self.conn.flush()?;
        Ok(())
    }

    /// Ctrl and Shift held, in that order.
    pub fn modifiers(&self) -> (bool, bool) {
        let m = lock(&self.state).modifiers;
        (m.ctrl, m.shift)
    }

    /// A titled toplevel; `class` is its app id. Sizes are in points. It
    /// maps when its first picture arrives after the compositor's first
    /// configure ([`Event::Expose`] says when to draw).
    pub fn create_app_window(
        &self,
        class: &str,
        title: &str,
        size: (u32, u32),
        min: (u32, u32),
    ) -> Result<AppWindow> {
        let mut state = lock(&self.state);
        let surface = state.compositor.create_surface(&self.qh);
        surface.set_buffer_scale(state.buffer_scale);
        let window = state
            .xdg
            .create_window(surface, WindowDecorations::RequestServer, &self.qh);
        window.set_title(title);
        window.set_app_id(class);
        window.set_min_size(Some(min));
        window.commit();
        let id = state.next_id;
        state.next_id += 1;
        state.windows.push(Win {
            id,
            role: Role::Window(window),
            size,
            configured: false,
            buffer: None,
            desktop: false,
            reserve: (0, 0),
            drops: false,
        });
        drop(state);
        self.conn.flush()?;
        Ok(AppWindow { id })
    }

    /// A strip at a screen edge: a top-layer surface named `name` that takes
    /// no keyboard. Placed by [`Panel::set_geometry`] and the `reserve_*`
    /// calls; maps with its first picture.
    pub fn create_panel(&self, name: &str) -> Result<Panel> {
        let id = self.create_layer(name, Layer::Top, KeyboardInteractivity::None)?;
        Ok(Panel { id })
    }

    /// The desktop's background: a background-layer surface over the whole
    /// first output, also under the panels, that takes the keyboard when
    /// clicked. The compositor says how big it is; then
    /// [`Event::Configure`] for [`SCREEN`] tells the desktop to draw.
    pub fn create_background(&self) -> Result<Background> {
        let id = self.create_layer(
            "desktop",
            Layer::Background,
            KeyboardInteractivity::OnDemand,
        )?;
        if let Some(win) = lock(&self.state).window(id) {
            win.desktop = true;
            // Files are dropped on the desktop, as on X11.
            win.drops = true;
        }
        self.layer_change(id, |layer, _| {
            layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
            layer.set_size(0, 0);
        })?;
        Ok(Background { id })
    }

    /// The first output's area in pixels that our panels leave free (the
    /// menu bar at the top, a dock that reserves space at the bottom).
    /// Other programs' panels are not known to a client. `None` before the
    /// output is known.
    pub fn workarea(&self) -> Option<(i32, i32, u32, u32)> {
        let (x, y, w, h) = self.monitors().first().copied()?;
        let state = lock(&self.state);
        let (top, bottom) = state.windows.iter().fold((0u32, 0u32), |(t, b), win| {
            (t.max(win.reserve.0), b.max(win.reserve.1))
        });
        let px = |points: u32| mimshel_render::to_px(points, state.scale);
        let points_y = u32::try_from(y).ok()?.checked_add(top)?;
        Some((
            i32::try_from(px(u32::try_from(x).ok()?)).ok()?,
            i32::try_from(px(points_y)).ok()?,
            px(w),
            px(h.saturating_sub(top).saturating_sub(bottom)),
        ))
    }

    /// A popup: an overlay-layer surface named `name`, shown and hidden by
    /// [`Popup::show`] and [`Popup::hide`].
    pub fn create_popup(&self, name: &str) -> Result<Popup> {
        let id = self.create_layer(name, Layer::Overlay, KeyboardInteractivity::None)?;
        Ok(Popup { id })
    }

    fn create_layer(&self, name: &str, layer: Layer, keys: KeyboardInteractivity) -> Result<u32> {
        let mut guard = lock(&self.state);
        let state = &mut *guard;
        let shell = state
            .layers
            .as_ref()
            .ok_or("the compositor has no wlr-layer-shell")?;
        let surface = state.compositor.create_surface(&self.qh);
        surface.set_buffer_scale(state.buffer_scale);
        let layer = shell.create_layer_surface(&self.qh, surface, layer, Some(name), None);
        layer.set_keyboard_interactivity(keys);
        layer.set_anchor(Anchor::TOP | Anchor::LEFT);
        // Placed by the part itself, from the screen's edge: the compositor
        // must not move it out of other panels' reserved space (with the
        // default 0 a menu opened one menu-bar height too low).
        layer.set_exclusive_zone(-1);
        layer.set_size(1, 1);
        let id = state.next_id;
        state.next_id += 1;
        state.windows.push(Win {
            id,
            role: Role::Layer(layer),
            size: (1, 1),
            configured: false,
            buffer: None,
            desktop: false,
            reserve: (0, 0),
            drops: false,
        });
        Ok(id)
    }

    /// Output rectangles in points.
    pub fn monitors(&self) -> Vec<(i32, i32, u32, u32)> {
        let state = lock(&self.state);
        state
            .outputs
            .outputs()
            .filter_map(|o| state.outputs.info(&o))
            .filter_map(|info| {
                let (x, y) = info.logical_position?;
                let (w, h) = info.logical_size?;
                Some((x, y, u32::try_from(w).ok()?, u32::try_from(h).ok()?))
            })
            .collect()
    }

    /// The first output in points: where the menu bar and the dock go.
    pub fn primary_area(&self) -> (i32, i32, u32, u32) {
        self.monitors().first().copied().unwrap_or((0, 0, 0, 0))
    }

    /// Tell the parts that the area our panels leave free has changed.
    fn work_area_changed(&self) -> Result<()> {
        lock(&self.state).events.push_back(Event::Property {
            window: SCREEN,
            what: Property::WorkArea,
        });
        self.wake_reader()
    }

    fn wake_reader(&self) -> Result<()> {
        match retry_on_intr(|| write(&self.wake, &1u64.to_ne_bytes())) {
            Ok(_) | Err(rustix::io::Errno::AGAIN) => Ok(()),
            Err(error) => Err(error.into()),
        }
    }

    /// Send a layer surface's new state: commit without a picture, which the
    /// compositor answers with a configure (and an [`Event::Expose`]).
    fn layer_change(&self, id: u32, change: impl FnOnce(&LayerSurface, &mut Win)) -> Result<()> {
        let mut state = lock(&self.state);
        if let Some(win) = state.window(id)
            && let Some(layer) = win.layer().cloned()
        {
            change(&layer, win);
            layer.commit();
        }
        drop(state);
        self.conn.flush()?;
        Ok(())
    }
}

impl AppWindow {
    pub fn id(&self) -> u32 {
        self.id
    }

    /// Let files be dropped on this window.
    pub fn accept_drops(&self, d: &Display) -> Result<()> {
        if let Some(win) = lock(&d.state).window(self.id) {
            win.drops = true;
        }
        Ok(())
    }

    /// Nothing to do: a Wayland window maps with its first picture.
    pub fn show(&self, d: &Display) -> Result<()> {
        d.conn.flush()?;
        Ok(())
    }

    pub fn set_title(&self, d: &Display, title: &str) -> Result<()> {
        if let Some(w) = lock(&d.state).window(self.id)
            && let Role::Window(window) = &w.role
        {
            window.set_title(title);
        }
        d.conn.flush()?;
        Ok(())
    }

    /// Change the size: the next picture has the new size. Tells the window
    /// itself through [`Event::Configure`], as the X11 server would.
    pub fn resize(&self, d: &Display, size: (u32, u32)) -> Result<()> {
        let mut state = lock(&d.state);
        if let Some(w) = state.window(self.id) {
            w.size = size;
        }
        state.events.push_back(Event::Configure { window: self.id });
        drop(state);
        d.wake_reader()
    }

    /// The size in points.
    pub fn size(&self, d: &Display) -> Option<(u32, u32)> {
        lock(&d.state).window(self.id).map(|w| w.size)
    }

    /// Show a picture the size of the window, in pixels.
    pub fn present(&self, d: &Display, image: &impl Image) -> Result<()> {
        present(d, self.id, image.image(), None)
    }

    /// Show only `(x0, y0, x1, y1)` of a whole-window picture: written into
    /// the last buffer when the compositor has released it, else the whole
    /// picture goes into a new buffer.
    pub fn present_rect(
        &self,
        d: &Display,
        image: &impl Image,
        rect: (u32, u32, u32, u32),
    ) -> Result<()> {
        present(d, self.id, image.image(), Some(rect))
    }

    pub fn destroy(&self, d: &Display) -> Result<()> {
        forget(d, self.id)
    }
}

impl Panel {
    /// Send Escape to the panel only while an icon is being dragged.
    pub fn drag_keyboard(&self, d: &Display, enabled: bool) -> Result<bool> {
        d.layer_change(self.id, |layer, _| {
            layer.set_keyboard_interactivity(if enabled {
                KeyboardInteractivity::Exclusive
            } else {
                KeyboardInteractivity::None
            });
        })?;
        Ok(true)
    }

    pub fn id(&self) -> u32 {
        self.id
    }

    /// Nothing to do: the panel maps with its first picture.
    pub fn show(&self, d: &Display) -> Result<()> {
        d.conn.flush()?;
        Ok(())
    }

    /// Place it at `(x, y)` with size `w`×`h`, in points.
    pub fn set_geometry(&self, d: &Display, x: i32, y: i32, w: u32, h: u32) -> Result<()> {
        d.layer_change(self.id, |layer, win| {
            layer.set_anchor(Anchor::TOP | Anchor::LEFT);
            layer.set_margin(y, 0, 0, x);
            layer.set_size(w, h);
            win.size = (w, h);
        })
    }

    /// Where the pointer may click it, in panel points; the rest passes
    /// through to what is below.
    pub fn set_input(&self, d: &Display, rects: &[(i32, i32, u32, u32)]) -> Result<()> {
        let state = lock(&d.state);
        if let Some(win) = state.windows.iter().find(|w| w.id == self.id) {
            let region = Region::new(&state.compositor)?;
            for &(x, y, w, h) in rects {
                region.add(x, y, w as i32, h as i32);
            }
            win.surface().set_input_region(Some(region.wl_region()));
            win.commit();
        }
        drop(state);
        d.conn.flush()?;
        Ok(())
    }

    /// Keep `height` points at the top of the screen for this panel: windows
    /// are maximized below it (the layer surface's exclusive zone; the
    /// panel spans the whole width, `x_from..x_to` is for X11's struts).
    pub fn reserve_top(&self, d: &Display, height: u32, _x_from: u32, _x_to: u32) -> Result<()> {
        d.layer_change(self.id, |layer, win| {
            layer.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
            layer.set_exclusive_zone(zone(height));
            win.reserve.0 = height;
        })?;
        d.work_area_changed()
    }

    /// The same at the bottom; 0 reserves nothing.
    pub fn reserve_bottom(&self, d: &Display, height: u32, _x_from: u32, _x_to: u32) -> Result<()> {
        d.layer_change(self.id, |layer, win| {
            layer.set_exclusive_zone(zone(height));
            win.reserve.1 = height;
        })?;
        d.work_area_changed()
    }

    pub fn present(&self, d: &Display, image: &impl Image) -> Result<()> {
        present(d, self.id, image.image(), None)
    }

    /// Show only columns `x0..x1` of a whole-panel picture, in pixels.
    pub fn present_columns(&self, d: &Display, image: &impl Image, x0: u32, x1: u32) -> Result<()> {
        let pixmap = image.image();
        present(d, self.id, pixmap, Some((x0, 0, x1, pixmap.height())))
    }
}

impl Background {
    pub fn id(&self) -> u32 {
        self.id
    }

    /// Nothing to do: the surface maps with its first picture and is always
    /// the lowest one.
    pub fn show(&self, _: &Display) -> Result<()> {
        Ok(())
    }

    /// The whole picture, in pixels of the screen.
    pub fn set_wallpaper(&self, d: &Display, image: &tiny_skia::Pixmap) -> Result<()> {
        present(d, self.id, image, None)
    }

    /// Replace a part of the picture by `image` with its top left corner at
    /// `x`, `y` (pixels) — the cell of an icon, for example.
    pub fn update(&self, d: &Display, image: &tiny_skia::Pixmap, x: i32, y: i32) -> Result<()> {
        patch(d, self.id, image, x, y)
    }

    pub fn update_many<'a>(
        &self,
        d: &Display,
        patches: impl IntoIterator<Item = (&'a tiny_skia::Pixmap, i32, i32)>,
    ) -> Result<()> {
        patch_many(d, self.id, patches)
    }
}

impl Popup {
    pub fn id(&self) -> u32 {
        self.id
    }

    /// Show at `(x, y)` with size `w`×`h` (points) and take the keyboard.
    pub fn show(&self, d: &Display, x: i16, y: i16, w: u16, h: u16) -> Result<()> {
        self.place(d, (x, y, w, h), KeyboardInteractivity::Exclusive)
    }

    /// Show without taking the keyboard.
    pub fn show_passive(&self, d: &Display, x: i16, y: i16, w: u16, h: u16) -> Result<()> {
        self.place(d, (x, y, w, h), KeyboardInteractivity::None)
    }

    pub fn set_geometry(&self, d: &Display, x: i16, y: i16, w: u16, h: u16) -> Result<()> {
        d.layer_change(self.id, |layer, win| {
            layer.set_anchor(Anchor::TOP | Anchor::LEFT);
            layer.set_exclusive_zone(-1);
            layer.set_margin(i32::from(y), 0, 0, i32::from(x));
            layer.set_size(u32::from(w), u32::from(h));
            win.size = (u32::from(w), u32::from(h));
        })
    }

    fn place(
        &self,
        d: &Display,
        (x, y, w, h): (i16, i16, u16, u16),
        keys: KeyboardInteractivity,
    ) -> Result<()> {
        d.layer_change(self.id, |layer, win| {
            // Hiding unmapped it, and an unmapped layer surface is back to its
            // state right after creation (wlr-layer-shell): anchor, zone and
            // margins all go again, or the compositor centres it.
            layer.set_anchor(Anchor::TOP | Anchor::LEFT);
            layer.set_exclusive_zone(-1);
            layer.set_keyboard_interactivity(keys);
            layer.set_margin(i32::from(y), 0, 0, i32::from(x));
            layer.set_size(u32::from(w), u32::from(h));
            win.size = (u32::from(w), u32::from(h));
        })
    }

    /// Unmap: attach no picture. Showing again waits for a new configure.
    pub fn hide(&self, d: &Display) -> Result<()> {
        let mut state = lock(&d.state);
        if let Some(win) = state.window(self.id) {
            win.surface().attach(None, 0, 0);
            win.commit();
            win.configured = false;
            win.buffer = None;
        }
        drop(state);
        d.conn.flush()?;
        Ok(())
    }

    /// The same as [`Popup::hide`]: the keyboard was never taken.
    pub fn hide_passive(&self, d: &Display) -> Result<()> {
        self.hide(d)
    }

    pub fn present(&self, d: &Display, image: &impl Image) -> Result<()> {
        present(d, self.id, image.image(), None)
    }

    /// Redraw a damaged region of a full popup buffer.
    pub fn present_rect(
        &self,
        d: &Display,
        image: &impl Image,
        rect: (u32, u32, u32, u32),
    ) -> Result<()> {
        present(d, self.id, image.image(), Some(rect))
    }

    /// Replace a part of the picture shown, with `image`'s top left corner
    /// at `x`, `y` (pixels).
    pub fn present_at(&self, d: &Display, image: &impl Image, x: i32, y: i32) -> Result<()> {
        patch(d, self.id, image.image(), x, y)
    }

    /// Let the pointer through to what is below (the picture of files being
    /// dragged, the selection band): an empty input region.
    pub fn pass_through(&self, d: &Display) -> Result<()> {
        let state = lock(&d.state);
        if let Some(win) = state.windows.iter().find(|w| w.id == self.id) {
            let region = Region::new(&state.compositor)?;
            win.surface().set_input_region(Some(region.wl_region()));
            win.commit();
        }
        drop(state);
        d.conn.flush()?;
        Ok(())
    }
}

/// The exclusive zone for reserving `height` points: none at all is -1
/// ("place me from the edge, ignore other panels"), not 0, which would move
/// the surface out of the menu bar's reserved strip.
fn zone(height: u32) -> i32 {
    if height == 0 {
        -1
    } else {
        i32::try_from(height).unwrap_or(i32::MAX)
    }
}

/// Forget surface `id` (dropping it destroys it on the server).
fn forget(d: &Display, id: u32) -> Result<()> {
    let mut state = lock(&d.state);
    state.windows.retain(|w| w.id != id);
    if state.focus == Some(id) {
        state.focus = None;
        state.held = None;
    }
    drop(state);
    d.conn.flush()?;
    Ok(())
}

/// Show `pixmap` (the whole surface, in pixels) on surface `id`; with `rect`
/// only those pixels change — written into the last buffer when the
/// compositor has released it, else the whole picture goes into a new one.
fn present(
    d: &Display,
    id: u32,
    pixmap: &tiny_skia::Pixmap,
    rect: Option<(u32, u32, u32, u32)>,
) -> Result<()> {
    let rect = rect.unwrap_or((0, 0, pixmap.width(), pixmap.height()));
    {
        let mut guard = lock(&d.state);
        let state = &mut *guard;
        let (w, h) = (pixmap.width(), pixmap.height());
        let stride = w * 4;
        let pool = match &mut state.pool {
            Some(pool) => pool,
            slot => slot.insert(SlotPool::new((stride * h) as usize, &state.shm)?),
        };
        let Some(win) = state.windows.iter_mut().find(|win| win.id == id) else {
            return Ok(());
        };
        if !win.configured {
            // Too early: the compositor's first configure brings an Expose.
            return Ok(());
        }
        let reuse = win
            .buffer
            .as_ref()
            .filter(|b| b.height() == h as i32 && b.stride() == stride as i32)
            .is_some_and(|b| pool.canvas(b).is_some());
        let rect = if reuse {
            rect
        } else {
            let (buffer, _) =
                pool.create_buffer(w as i32, h as i32, stride as i32, wl_shm::Format::Argb8888)?;
            win.buffer = Some(buffer);
            (0, 0, w, h)
        };
        let Some(buffer) = &win.buffer else {
            return Ok(());
        };
        let Some(canvas) = pool.canvas(buffer) else {
            return Ok(());
        };
        copy_rect(pixmap, canvas, rect);
        let surface = win.surface();
        let (x0, y0, x1, y1) = rect;
        surface.damage_buffer(
            x0 as i32,
            y0 as i32,
            x1.saturating_sub(x0) as i32,
            y1.saturating_sub(y0) as i32,
        );
        buffer.attach_to(surface)?;
        win.commit();
    }
    d.conn.flush()?;
    Ok(())
}

/// Put `image` into the picture surface `id` shows, with its top left corner
/// at `x`, `y` (pixels); what lies outside the picture is cut off. Nothing
/// happens while the surface shows no picture yet. The picture lives in the
/// shared buffer only: when the compositor still holds that buffer, its
/// content is copied into a new one first.
fn patch(d: &Display, id: u32, image: &tiny_skia::Pixmap, x: i32, y: i32) -> Result<()> {
    patch_many(d, id, std::iter::once((image, x, y)))
}

/// Only acquire, attach and commit one buffer for the entire frame.
fn patch_many<'a>(
    d: &Display,
    id: u32,
    patches: impl IntoIterator<Item = (&'a tiny_skia::Pixmap, i32, i32)>,
) -> Result<()> {
    {
        let mut guard = lock(&d.state);
        let state = &mut *guard;
        let Some(pool) = &mut state.pool else {
            return Ok(());
        };
        let Some(win) = state.windows.iter_mut().find(|win| win.id == id) else {
            return Ok(());
        };
        let Some(buffer) = &win.buffer else {
            return Ok(());
        };
        let (stride, height) = (buffer.stride(), buffer.height());
        let (bw, bh) = ((stride / 4).max(0) as usize, height.max(0) as usize);
        if pool.canvas(buffer).is_none() {
            let slot = buffer.slot();
            let shown: Vec<u8> = pool
                .raw_data_mut(&slot)
                .get(..bw * bh * 4)
                .map(<[u8]>::to_vec)
                .unwrap_or_default();
            let (fresh, canvas) =
                pool.create_buffer(stride / 4, height, stride, wl_shm::Format::Argb8888)?;
            if let Some(to) = canvas.get_mut(..shown.len()) {
                to.copy_from_slice(&shown);
            }
            win.buffer = Some(fresh);
        }
        let Some(buffer) = &win.buffer else {
            return Ok(());
        };
        let Some(canvas) = pool.canvas(buffer) else {
            return Ok(());
        };
        let surface = win.surface();
        let mut dirty = false;
        for (image, x, y) in patches {
            if let Some(rect) = paste(image, canvas, (bw, bh), (x, y)) {
                surface.damage_buffer(rect.0, rect.1, rect.2, rect.3);
                dirty = true;
            }
        }
        if !dirty {
            return Ok(());
        }
        buffer.attach_to(surface)?;
        win.commit();
    }
    d.conn.flush()?;
    Ok(())
}

/// Copy a premultiplied RGBA picture into an ARGB8888 buffer of `size`
/// pixels at `at`, cut to the buffer. The rectangle that changed
/// (`x, y, width, height`), or `None` when the picture lies outside.
fn paste(
    image: &tiny_skia::Pixmap,
    canvas: &mut [u8],
    (bw, bh): (usize, usize),
    (x, y): (i32, i32),
) -> Option<(i32, i32, i32, i32)> {
    let (iw, ih) = (i64::from(image.width()), i64::from(image.height()));
    let (x, y) = (i64::from(x), i64::from(y));
    // The part of the picture that lands inside the buffer.
    let (x0, y0) = (x.max(0), y.max(0));
    let (x1, y1) = ((x + iw).min(bw as i64), (y + ih).min(bh as i64));
    if x0 >= x1 || y0 >= y1 {
        return None;
    }
    let src = image.data();
    for row in y0..y1 {
        let from = (((row - y) * iw + (x0 - x)) * 4) as usize;
        let to = ((row * bw as i64 + x0) * 4) as usize;
        let len = ((x1 - x0) * 4) as usize;
        let (Some(src), Some(dst)) = (src.get(from..from + len), canvas.get_mut(to..to + len))
        else {
            return None;
        };
        for (s, d) in src
            .as_chunks::<4>()
            .0
            .iter()
            .zip(dst.as_chunks_mut::<4>().0)
        {
            *d = [s[2], s[1], s[0], s[3]];
        }
    }
    Some((x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32))
}

/// Copy `rect` of a premultiplied RGBA picture into an ARGB8888 shm buffer
/// (little-endian: B, G, R, A).
fn copy_rect(
    pixmap: &tiny_skia::Pixmap,
    canvas: &mut [u8],
    (x0, y0, x1, y1): (u32, u32, u32, u32),
) {
    let w = pixmap.width() as usize;
    let src = pixmap.data();
    let (x0, x1) = (x0 as usize, (x1 as usize).min(w));
    let y1 = (y1 as usize).min(pixmap.height() as usize);
    for y in y0 as usize..y1 {
        let from = (y * w + x0) * 4;
        let to = (y * w + x1) * 4;
        let (Some(src), Some(dst)) = (src.get(from..to), canvas.get_mut(from..to)) else {
            return;
        };
        for (s, d) in src
            .as_chunks::<4>()
            .0
            .iter()
            .zip(dst.as_chunks_mut::<4>().0)
        {
            *d = [s[2], s[1], s[0], s[3]];
        }
    }
}

impl State {
    fn window(&mut self, id: u32) -> Option<&mut Win> {
        self.windows.iter_mut().find(|w| w.id == id)
    }

    fn id_of(&self, surface: &wl_surface::WlSurface) -> Option<u32> {
        self.windows
            .iter()
            .find(|w| w.surface() == surface)
            .map(|w| w.id)
    }

    /// A repeat that is due now (`Ok`), or how long until the next one
    /// (`Err(None)` — no key held).
    fn repeat_due(&mut self, now: Instant) -> std::result::Result<Event, Option<Duration>> {
        let interval = self.repeat.map(|(_, interval)| interval);
        match (&mut self.held, interval) {
            (Some(held), Some(interval)) if held.next <= now => {
                held.next = now + interval;
                Ok(Event::Key(held.key))
            }
            (Some(held), Some(_)) => Err(Some(held.next - now)),
            _ => Err(None),
        }
    }

    fn key_press(&self, event: &KeyEvent) -> KeyPress {
        let m = self.modifiers;
        let key = mimshel_platform::special_key(event.keysym.raw()).unwrap_or_else(|| {
            // The keysym already follows the layout, Shift and Caps Lock.
            match event.keysym.key_char() {
                Some(c) if !c.is_control() => Key::Char(c),
                _ => Key::Other,
            }
        });
        KeyPress {
            key,
            ctrl: m.ctrl,
            shift: m.shift,
            alt: m.alt,
            logo: m.logo,
        }
    }
}

impl CompositorHandler for State {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: i32,
    ) {
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for State {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}

    /// The screen changed its size, place or scale.
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.events.push_back(Event::Configure { window: SCREEN });
    }

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.events.push_back(Event::Configure { window: SCREEN });
    }
}

impl WindowHandler for State {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, window: &Window) {
        if let Some(id) = self.id_of(window.wl_surface()) {
            self.events.push_back(Event::Close { window: id });
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        window: &Window,
        configure: WindowConfigure,
        _: u32,
    ) {
        let Some(id) = self.id_of(window.wl_surface()) else {
            return;
        };
        let Some(win) = self.window(id) else {
            return;
        };
        let size = match configure.new_size {
            (Some(w), Some(h)) => (w.get(), h.get()),
            _ => win.size,
        };
        let changed = size != win.size;
        let first = !win.configured;
        win.size = size;
        win.configured = true;
        if changed {
            win.buffer = None;
            self.events.push_back(Event::Configure { window: id });
        }
        if first || changed {
            self.events.push_back(Event::Expose { window: id });
        }
    }
}

impl LayerShellHandler for State {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if let Some(id) = self.id_of(layer.wl_surface()) {
            self.events.push_back(Event::Close { window: id });
        }
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        let Some(id) = self.id_of(layer.wl_surface()) else {
            return;
        };
        let Some(win) = self.window(id) else {
            return;
        };
        let (w, h) = configure.new_size;
        let size = (
            if w == 0 { win.size.0 } else { w },
            if h == 0 { win.size.1 } else { h },
        );
        let changed = size != win.size;
        let first = !win.configured;
        let desktop = win.desktop;
        win.size = size;
        win.configured = true;
        if changed {
            win.buffer = None;
            self.events.push_back(Event::Configure { window: id });
        }
        if first || changed {
            self.events.push_back(Event::Expose { window: id });
            // The background follows the screen: its size is the screen's,
            // and only now can the desktop's picture be shown.
            if desktop {
                self.events.push_back(Event::Configure { window: SCREEN });
            }
        }
    }
}

impl SeatHandler for State {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = self.seats.get_keyboard(qh, &seat, None).ok();
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seats.get_pointer(qh, &seat).ok();
        }
        self.dnd.attach(qh, &seat);
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard
            && let Some(keyboard) = self.keyboard.take()
        {
            keyboard.release();
            self.held = None;
        }
        if capability == Capability::Pointer
            && let Some(pointer) = self.pointer.take()
        {
            pointer.release();
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for State {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        surface: &wl_surface::WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
        self.focus = self.id_of(surface);
        self.events.push_back(Event::Property {
            window: 0,
            what: Property::ActiveWindow,
        });
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: &wl_surface::WlSurface,
        _: u32,
    ) {
        self.focus = None;
        self.held = None;
        self.events.push_back(Event::Property {
            window: 0,
            what: Property::ActiveWindow,
        });
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        let key = self.key_press(&event);
        self.events.push_back(Event::Key(key));
        self.held = match (self.repeat, key.key) {
            (_, Key::Other) | (None, _) => None,
            (Some((delay, _)), _) => Some(Held {
                key,
                code: event.raw_code,
                next: Instant::now() + delay,
            }),
        };
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        if self.held.as_ref().is_some_and(|h| h.code == event.raw_code) {
            self.held = None;
        }
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        layout: u32,
    ) {
        self.modifiers = modifiers;
        if let Some(event) = self.layouts.typing_in(layout) {
            self.events.push_back(event);
        }
    }

    fn update_repeat_info(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_keyboard::WlKeyboard,
        info: RepeatInfo,
    ) {
        self.repeat = match info {
            RepeatInfo::Repeat { rate, delay } => Some((
                Duration::from_millis(u64::from(delay)),
                Duration::from_millis(1000 / u64::from(NonZeroU32::get(rate))),
            )),
            RepeatInfo::Disable => None,
        };
    }
}

impl PointerHandler for State {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            let Some(window) = self.id_of(&event.surface) else {
                continue;
            };
            // Surface coordinates are points (the buffer scale matches).
            let (x, y) = (
                event.position.0.floor() as i16,
                event.position.1.floor() as i16,
            );
            match event.kind {
                PointerEventKind::Enter { .. } => {
                    self.events.push_back(Event::Enter { window, x, y });
                }
                PointerEventKind::Leave { .. } => {
                    // A drag of ours takes the pointer away from its window;
                    // to the part the pointer is still there, dragging.
                    if !self.dnd.dragging() {
                        self.events.push_back(Event::Leave { window });
                    }
                }
                PointerEventKind::Motion { .. } => {
                    self.events.push_back(Event::Motion { window, x, y });
                }
                PointerEventKind::Press { button, serial, .. } => {
                    self.dnd.press = Some(serial);
                    if let Some(button) = x11_button(button) {
                        self.events.push_back(Event::Button {
                            window,
                            x,
                            y,
                            button,
                        });
                    }
                }
                PointerEventKind::Release { button, .. } => {
                    if let Some(button) = x11_button(button) {
                        self.events.push_back(Event::Release {
                            window,
                            x,
                            y,
                            button,
                        });
                    }
                }
                PointerEventKind::Axis { vertical, .. } => {
                    // The wheel as X11 buttons 4 (up) and 5 (down), one per step.
                    let steps = if vertical.discrete != 0 {
                        vertical.discrete
                    } else {
                        (vertical.absolute / 10.0).round() as i32
                    };
                    let button = if steps < 0 { 4 } else { 5 };
                    for _ in 0..steps.unsigned_abs().min(10) {
                        self.events.push_back(Event::Button {
                            window,
                            x,
                            y,
                            button,
                        });
                        self.events.push_back(Event::Release {
                            window,
                            x,
                            y,
                            button,
                        });
                    }
                }
            }
        }
    }
}

/// Linux button codes as the X11 button numbers the shell's parts know.
fn x11_button(code: u32) -> Option<u8> {
    Some(match code {
        BTN_LEFT => 1,
        BTN_MIDDLE => 2,
        BTN_RIGHT => 3,
        BTN_SIDE => 8,
        BTN_EXTRA => 9,
        _ => return None,
    })
}

impl ShmHandler for State {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for State {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }

    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(State);
delegate_output!(State);
delegate_shm!(State);
delegate_seat!(State);
delegate_keyboard!(State);
delegate_pointer!(State);
delegate_xdg_shell!(State);
delegate_xdg_window!(State);
delegate_layer!(State);
delegate_registry!(State);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_reservation_is_minus_one() {
        assert_eq!(zone(0), -1);
        assert_eq!(zone(25), 25);
    }

    #[test]
    fn buttons_like_x11() {
        assert_eq!(x11_button(BTN_LEFT), Some(1));
        assert_eq!(x11_button(BTN_MIDDLE), Some(2));
        assert_eq!(x11_button(BTN_RIGHT), Some(3));
        assert_eq!(x11_button(0x1234), None);
    }

    #[test]
    fn copies_a_rectangle_as_bgra() {
        let mut pixmap = tiny_skia::Pixmap::new(3, 2).unwrap();
        pixmap.fill(tiny_skia::Color::from_rgba8(10, 20, 30, 255));
        let mut canvas = vec![0u8; 3 * 2 * 4];
        copy_rect(&pixmap, &mut canvas, (1, 1, 3, 2));
        // Only the second row, from the second pixel on.
        assert_eq!(&canvas[..16], &[0; 16]);
        assert_eq!(&canvas[16..20], &[30, 20, 10, 255]);
        assert_eq!(&canvas[20..24], &[30, 20, 10, 255]);
    }
}

#[cfg(test)]
mod paste_tests {
    use super::paste;

    /// The rectangle that changed.
    type Changed = Option<(i32, i32, i32, i32)>;

    /// A 4×3 buffer of zeroes and a 2×2 picture of one colour.
    fn try_at(at: (i32, i32)) -> (Changed, Vec<u8>) {
        let mut picture = tiny_skia::Pixmap::new(2, 2).unwrap();
        picture.fill(tiny_skia::Color::from_rgba8(10, 20, 30, 255));
        let mut canvas = vec![0u8; 4 * 3 * 4];
        let rect = paste(&picture, &mut canvas, (4, 3), at);
        // Which pixels were written: red goes third (B, G, R, A).
        let written = canvas.as_chunks::<4>().0.iter().map(|p| p[2]).collect();
        (rect, written)
    }

    #[test]
    fn a_piece_lands_where_it_is_put_with_the_colours_swapped() {
        let (rect, written) = try_at((1, 1));
        assert_eq!(rect, Some((1, 1, 2, 2)));
        assert_eq!(written, [0, 0, 0, 0, 0, 10, 10, 0, 0, 10, 10, 0]);
        let mut picture = tiny_skia::Pixmap::new(1, 1).unwrap();
        picture.fill(tiny_skia::Color::from_rgba8(10, 20, 30, 255));
        let mut canvas = vec![0u8; 4];
        paste(&picture, &mut canvas, (1, 1), (0, 0));
        assert_eq!(canvas, [30, 20, 10, 255]);
    }

    #[test]
    fn a_piece_over_the_edge_is_cut_and_one_outside_changes_nothing() {
        // Over the right and bottom edges: one pixel is left.
        let (rect, written) = try_at((3, 2));
        assert_eq!(rect, Some((3, 2, 1, 1)));
        assert_eq!(written, [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 10]);
        // Over the left and top edges.
        let (rect, written) = try_at((-1, -1));
        assert_eq!(rect, Some((0, 0, 1, 1)));
        assert_eq!(written, [10, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        for outside in [(4, 0), (0, 3), (-2, 0), (0, -2), (100, 100)] {
            let (rect, written) = try_at(outside);
            assert_eq!(rect, None, "{outside:?}");
            assert!(written.iter().all(|p| *p == 0), "{outside:?}");
        }
    }
}
