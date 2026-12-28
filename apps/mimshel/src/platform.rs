//! The shell's one door to the screen (docs/platform.md). Shell parts
//! (`*_ui.rs`) reach windows, input and outputs through this module only,
//! never through `mimshel_x11` or `mimshel_wayland`. The backend is chosen
//! once, when the display is connected: Wayland when `WAYLAND_DISPLAY` is
//! set (inside our compositor), X11 otherwise; `MIMSHEL_BACKEND=x11|wayland`
//! decides by hand. The parts do not change (docs/wayland-plan.md).
//! On Wayland only what one app window needs exists so far (step 2.4 of
//! docs/compositor.md); the rest answers "nothing" there, or an error for
//! calls that create something, until it gets its Wayland side.
//!
//! Methods are named for what a part needs, not for how X11 does it, and
//! each says what it maps to on Wayland when that is not obvious. Only
//! what the parts use is here, and nothing else in the program names
//! `mimshel_x11` (a test below checks it). The door costs nothing: thin
//! calls, no state, no copies (docs/platform.md, rule 7).

pub use mimshel_core::windows::WindowInfo;
pub use mimshel_platform::{Capability, DragTarget, Event, Key, KeyPress, Property, Result};
use mimshel_render::Image;

/// The connection to the screen: one per process.
pub struct Display {
    backend: Backend,
}

// One per process and never moved about: boxing the bigger side would
// put a pointer between every door call and its backend for nothing.
#[allow(clippy::large_enum_variant)]
enum Backend {
    X11(mimshel_x11::Display),
    Wayland(mimshel_wayland::Display),
}

/// What a door call answers on Wayland while it has no Wayland side yet.
const NOT_ON_WAYLAND: &str = "not available on Wayland yet";

/// What the Wayland side cannot do yet: every door call that answers
/// "nothing" there names one of these, and a test below keeps the list and
/// the calls the same. A capability leaves the list when the last of its
/// calls has its Wayland side.
const WAYLAND_LACKS: &[Capability] = &[
    Capability::ScreenLock,
    Capability::ShortcutCapture,
    Capability::Trackpad,
    Capability::Workspaces,
    Capability::WindowProperties,
    Capability::PointerPosition,
    Capability::ScreenCapture,
];

/// Calls the X11 backend; on Wayland gives `$none` until that call has its
/// Wayland side, and `$lacks` names the [`Capability`] that is missing
/// there for it. Harmless actions (watching, activating, grabbing) answer
/// `Ok` there and do nothing, so a part keeps running; calls that would
/// create something answer an error through [`Display::x11`].
macro_rules! x11_or {
    ($d:expr, $lacks:ident, $none:expr, |$x:ident| $body:expr) => {
        match &$d.backend {
            Backend::X11($x) => $body,
            Backend::Wayland(_) => {
                const _: Capability = Capability::$lacks;
                $none
            }
        }
    };
}

/// Calls a wrapper's own backend with the matching display: `$x11` with the
/// X11 object and display, `$wl` with the Wayland ones; a wrapper and a
/// display of different backends cannot meet (one display per process), so
/// that case is an error.
macro_rules! on_backend {
    ($obj:expr, $kind:ident, $d:expr, |$o:ident, $disp:ident| $x11:expr, $wl:expr) => {
        match ($obj, &$d.backend) {
            ($kind::X11($o), Backend::X11($disp)) => $x11,
            ($kind::Wayland($o), Backend::Wayland($disp)) => $wl,
            _ => Err(NOT_ON_WAYLAND.into()),
        }
    };
}

impl Display {
    pub fn connect() -> Result<Self> {
        let wanted = mimshel_core::names::env("BACKEND").and_then(|v| v.into_string().ok());
        let wayland = match wanted.as_deref() {
            Some("wayland") => true,
            Some("x11") => false,
            _ => std::env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty()),
        };
        let backend = if wayland {
            Backend::Wayland(mimshel_wayland::Display::connect()?)
        } else {
            Backend::X11(mimshel_x11::Display::connect()?)
        };
        Ok(Self { backend })
    }

    /// The X11 display, or an error on Wayland (for calls with no Wayland
    /// side yet): `lacks` is the capability missing there.
    fn x11(&self, lacks: Capability) -> Result<&mimshel_x11::Display> {
        match &self.backend {
            Backend::X11(x) => Ok(x),
            Backend::Wayland(_) => Err(format!("{NOT_ON_WAYLAND}: {lacks:?}").into()),
        }
    }

    /// Whether this screen can do `what`. A part that offers something asks
    /// this — what the screen can do, never which screen it is — so that a
    /// control with nothing behind it is not shown. X11 can do all of it;
    /// Wayland cannot do what is in [`WAYLAND_LACKS`] yet.
    pub fn can(&self, what: Capability) -> bool {
        match &self.backend {
            Backend::X11(_) => true,
            Backend::Wayland(_) => !WAYLAND_LACKS.contains(&what),
        }
    }

    /// The wallpaper and icons layer. Wayland: layer-shell background layer.
    pub fn create_background(&self) -> Result<Background> {
        Ok(match &self.backend {
            Backend::X11(x) => Background::X11(x.create_desktop()?),
            Backend::Wayland(w) => Background::Wayland(w.create_background()?),
        })
    }

    /// Whether other programs have desktop windows (a video wallpaper),
    /// and those of them above our background `ours` (`None` while the
    /// window manager has not taken ours). Wayland: other clients'
    /// background-layer surfaces — there are none: our compositor gives the
    /// layers to the shell alone.
    pub fn foreign_desktops(&self, ours: u32) -> (bool, Option<Vec<u32>>) {
        match &self.backend {
            Backend::X11(x) => x.foreign_desktops(ours),
            Backend::Wayland(_) => (false, Some(Vec::new())),
        }
    }

    /// Output rectangles in points. Wayland: outputs from our compositor.
    pub fn monitors(&self) -> Vec<(i32, i32, u32, u32)> {
        match &self.backend {
            Backend::X11(x) => x.monitors(),
            Backend::Wayland(w) => w.monitors(),
        }
    }

    /// Current index and count. Wayland will need the compositor's
    /// workspace group for the primary output.
    pub fn workspaces(&self) -> Option<(u32, u32)> {
        x11_or!(self, Workspaces, None, |x| x.workspaces())
    }

    pub fn watch_input_devices(&self) -> Result<()> {
        x11_or!(self, Trackpad, Ok(()), |x| x.watch_input_devices())
    }

    pub fn set_gesture_test(&self, window: u32, levels: Option<(u32, u32)>) -> Result<()> {
        x11_or!(self, Trackpad, Ok(()), |x| x
            .set_gesture_test(window, levels))
    }
    pub fn swipe_app(&self, window: u32) -> Option<String> {
        x11_or!(self, Trackpad, None, |x| x.swipe_app(window))
    }
    pub fn gesture_current(&self, window: u32) -> bool {
        x11_or!(self, Trackpad, false, |x| x.gesture_current(window))
    }

    pub fn trackpad_capable(&self) -> bool {
        x11_or!(self, Trackpad, false, |x| x.trackpad_capable())
    }

    pub fn watch_trackpad(&self, pad: &mimshel_core::trackpad::Trackpad) -> Result<()> {
        x11_or!(self, Trackpad, Ok(()), |x| x.watch_trackpad(pad))
    }

    pub fn zoom_at_pointer(&self, enlarge: bool) -> Result<()> {
        x11_or!(self, Trackpad, Ok(()), |x| x.zoom_at_pointer(enlarge))
    }

    pub fn show_desktop(&self, restore_if_shown: bool) -> Result<()> {
        x11_or!(self, Workspaces, Ok(()), |x| x
            .show_desktop(restore_if_shown))
    }

    /// Ask the compositor to activate the workspace at this zero-based index.
    pub fn switch_workspace(&self, index: u32) -> Result<()> {
        x11_or!(self, Workspaces, Ok(()), |x| x.switch_workspace(index))
    }

    /// Usable output area in points. Wayland: output minus exclusive zones.
    pub fn workarea(&self) -> Option<(i32, i32, u32, u32)> {
        match &self.backend {
            Backend::X11(x) => x.workarea(),
            // The output less what our own panels reserve.
            Backend::Wayland(w) => w.workarea(),
        }
    }

    /// Screen size in physical pixels. Wayland: compositor output bounds.
    pub fn screen_pixels(&self) -> (u16, u16) {
        match &self.backend {
            Backend::X11(x) => x.screen_pixels(),
            Backend::Wayland(w) => w.screen_size(),
        }
    }

    pub fn screen_asleep(&self) -> bool {
        matches!(&self.backend, Backend::X11(d) if d.screen_asleep())
    }

    /// Begin offering files. Wayland: `wl_data_device` / `wl_data_source`.
    pub fn drag_begin(&self, source: u32, paths: &[std::path::PathBuf]) {
        match &self.backend {
            Backend::X11(x) => x.drag_begin(source, paths),
            Backend::Wayland(w) => w.drag_begin(source, paths),
        }
    }

    /// Update a file drag. Wayland: `wl_data_device` / `wl_data_source`.
    pub fn drag_motion(&self, x: i16, y: i16, copy: bool) -> DragTarget {
        match &self.backend {
            Backend::X11(xd) => xd.drag_motion(x, y, copy),
            Backend::Wayland(w) => w.drag_motion(x, y, copy),
        }
    }

    pub fn drag_cancel(&self) {
        match &self.backend {
            Backend::X11(x) => x.drag_cancel(),
            Backend::Wayland(w) => w.drag_cancel(),
        }
    }

    /// End a file drag. Wayland: `wl_data_device` / `wl_data_source`.
    pub fn drag_end(&self) -> DragTarget {
        match &self.backend {
            Backend::X11(x) => x.drag_end(),
            Backend::Wayland(w) => w.drag_end(),
        }
    }

    /// Take received file paths. Wayland: read the `wl_data_device` offer.
    pub fn take_drop(&self, ticket: u64) -> Vec<std::path::PathBuf> {
        match &self.backend {
            Backend::X11(x) => x.take_drop(ticket),
            Backend::Wayland(w) => w.take_drop(ticket),
        }
    }

    /// A drop agreed as a move is carried out as a copy (another disk).
    /// Wayland: the same, `wl_data_offer.set_actions` before `finish`.
    pub fn drop_copied(&self, ticket: u64) {
        match &self.backend {
            Backend::X11(x) => x.drop_copied(ticket),
            Backend::Wayland(w) => w.drop_copied(ticket),
        }
    }

    /// Report completion after the file operation. Wayland: finish the
    /// `wl_data_offer` with the accepted result.
    pub fn finish_drop(&self, ticket: u64, success: bool) {
        match &self.backend {
            Backend::X11(x) => x.finish_drop(ticket, success),
            Backend::Wayland(w) => w.finish_drop(ticket, success),
        }
    }

    /// Wait for the next event (blocks).
    pub fn next_event(&self) -> Result<Event> {
        match &self.backend {
            Backend::X11(x) => x.next_event(),
            Backend::Wayland(w) => w.next_event(),
        }
    }

    /// Points to pixels: 1 point is this many pixels.
    pub fn scale(&self) -> f32 {
        match &self.backend {
            Backend::X11(x) => x.scale(),
            Backend::Wayland(w) => w.scale(),
        }
    }

    /// Convert points to pixels at the display's scale.
    pub fn px(&self, points: u32) -> u32 {
        match &self.backend {
            Backend::X11(x) => x.px(points),
            Backend::Wayland(w) => w.px(points),
        }
    }

    /// The whole screen in pixels. Wayland: the bounding box of the outputs.
    pub fn screen_size(&self) -> (u16, u16) {
        match &self.backend {
            Backend::X11(x) => x.screen_size(),
            Backend::Wayland(w) => w.screen_size(),
        }
    }

    /// Wait until everything sent so far has been handled. Wayland: a
    /// roundtrip.
    pub fn sync(&self) -> Result<()> {
        match &self.backend {
            Backend::X11(x) => x.sync(),
            Backend::Wayland(w) => w.sync(),
        }
    }

    /// The window that has keyboard focus, if it is one of ours or a
    /// program's. Wayland: foreign-toplevel state from our compositor;
    /// a part only compares it with its own windows.
    pub fn active_window(&self) -> Option<u32> {
        match &self.backend {
            Backend::X11(x) => x.active_window(),
            Backend::Wayland(w) => w.active_window(),
        }
    }

    /// Subscribe to active-window, window-list, work-area and screen/monitor
    /// changes. Wayland: our compositor sends desktop state and output changes.
    pub fn watch_desktop(&self) -> Result<()> {
        match &self.backend {
            Backend::X11(x) => x.watch_root(),
            // The compositor tells the shell's connection about the window
            // list and the active window without asking; the work area has
            // no Wayland side yet.
            Backend::Wayland(_) => Ok(()),
        }
    }

    /// Whether Ctrl and Shift are pressed, in that order; false on query failure.
    /// Wayland: the compositor knows the modifier state.
    pub fn modifiers(&self) -> (bool, bool) {
        match &self.backend {
            Backend::X11(x) => x.modifiers(),
            Backend::Wayland(w) => w.modifiers(),
        }
    }

    /// Bring a window forward and give it keyboard focus. Wayland: an
    /// activation request through foreign-toplevel management in our compositor.
    pub fn activate(&self, window: u32) -> Result<()> {
        match &self.backend {
            Backend::X11(x) => x.activate(window),
            Backend::Wayland(w) => w.activate(window),
        }
    }

    /// Find an already running app window by its class and try to raise it.
    /// Return whether it was found, even if activation failed. Wayland: find
    /// the single instance through our socket and ask it to activate its window.
    pub fn raise_app_window(&self, class: &str) -> bool {
        let Backend::X11(x) = &self.backend else {
            // Wayland: our socket will find the single instance (not yet).
            return false;
        };
        let open = x
            .client_list()
            .into_iter()
            .find(|&w| x.window_info(w).is_some_and(|i| i.instance == class));
        if let Some(w) = open {
            let _ = x.activate(w);
            return true;
        }
        false
    }

    /// An ordinary titled window with a frame from the window manager
    /// (`class` names it for the window manager, `min` is its smallest
    /// size, both in points). Wayland: an `xdg_toplevel`.
    pub fn create_app_window(
        &self,
        class: &str,
        title: &str,
        size: (u32, u32),
        min: (u32, u32),
    ) -> Result<AppWindow> {
        Ok(match &self.backend {
            Backend::X11(x) => AppWindow::X11(x.create_app_window(class, title, size, min)?),
            Backend::Wayland(w) => {
                AppWindow::Wayland(w.create_app_window(class, title, size, min)?)
            }
        })
    }

    /// Software animation timing, updated when the screen mode changes.
    pub fn animation_interval(&self) -> std::time::Duration {
        match &self.backend {
            Backend::X11(x) => x.primary_period(),
            Backend::Wayland(_) => None,
        }
        .unwrap_or_else(|| std::time::Duration::from_secs_f64(1.0 / 60.0))
    }

    /// The primary output's area in points. Wayland: the primary output
    /// chosen by our compositor.
    pub fn primary_area(&self) -> (i32, i32, u32, u32) {
        match &self.backend {
            Backend::X11(x) => x.primary_area(),
            Backend::Wayland(w) => w.primary_area(),
        }
    }

    /// A popup for transient shell UI. Wayland: an `xdg_popup` or a
    /// layer-shell surface for panels and full-screen overlays.
    pub fn create_popup(&self, name: &str) -> Result<Popup> {
        Ok(match &self.backend {
            Backend::X11(x) => Popup::X11(x.create_popup(name)?),
            Backend::Wayland(w) => Popup::Wayland(w.create_popup(name)?),
        })
    }

    /// A strip at a screen edge. Wayland: a layer-shell surface.
    pub fn create_panel(&self, name: &str) -> Result<Panel> {
        Ok(match &self.backend {
            Backend::X11(x) => Panel::X11(x.create_dock(name)?),
            Backend::Wayland(w) => Panel::Wayland(w.create_panel(name)?),
        })
    }

    /// Whether an event concerns the whole screen / desktop state rather
    /// than one window. Wayland: desktop/output state identified by our compositor.
    pub fn is_screen(&self, window: u32) -> bool {
        match &self.backend {
            Backend::X11(x) => window == x.root(),
            Backend::Wayland(_) => window == mimshel_wayland::SCREEN,
        }
    }

    /// A program window's metadata. Wayland: ext-foreign-toplevel-list /
    /// wlr-foreign-toplevel-management, implemented by our compositor.
    pub fn window_info(&self, window: u32) -> Option<WindowInfo> {
        match &self.backend {
            Backend::X11(x) => x.window_info(window),
            Backend::Wayland(w) => w.window_info(window),
        }
    }

    /// Wayland will need the active toplevel's fullscreen state.
    pub fn wallpaper_covered(&self, subscribe: bool) -> bool {
        x11_or!(self, WindowProperties, false, |xd| xd
            .wallpaper_covered(subscribe))
    }

    pub fn movie_playback(&self) -> bool {
        matches!(&self.backend, Backend::X11(_))
    }

    /// List program windows. Wayland: ext-foreign-toplevel-list.
    pub fn program_windows(&self) -> Vec<u32> {
        match &self.backend {
            Backend::X11(x) => x.client_list(),
            Backend::Wayland(w) => w.program_windows(),
        }
    }

    /// A program window's title. Wayland: foreign-toplevel metadata.
    pub fn window_title(&self, window: u32) -> String {
        match &self.backend {
            Backend::X11(x) => x.window_title(window),
            Backend::Wayland(w) => w.window_info(window).map(|i| i.title).unwrap_or_default(),
        }
    }

    /// A program window's icon at the requested size in points.
    /// Wayland: foreign-toplevel icon data from our compositor.
    pub fn window_icon(&self, window: u32, size: u32) -> Option<tiny_skia::Pixmap> {
        x11_or!(self, WindowProperties, None, |xd| xd
            .window_icon(window, size))
    }

    /// A program window's rectangle on screen, including its frame, in points.
    /// Wayland: our compositor knows the foreign toplevel's frame rectangle.
    pub fn window_frame(&self, window: u32) -> Option<(i32, i32, u32, u32)> {
        match &self.backend {
            Backend::X11(x) => x.frame_geometry(window),
            Backend::Wayland(w) => w.window_frame(window),
        }
    }

    /// Follow one program window's title, icon and state changes.
    /// Wayland: foreign-toplevel updates from our compositor.
    pub fn watch_window(&self, window: u32) -> Result<()> {
        match &self.backend {
            Backend::X11(x) => x.watch_window(window),
            // Every listed window's changes arrive without asking.
            Backend::Wayland(_) => Ok(()),
        }
    }

    /// Watch new program windows and their first frame.
    /// Wayland: our compositor tells the shell directly.
    pub fn watch_new_windows(&self) -> Result<()> {
        match &self.backend {
            Backend::X11(x) => x.watch_new_windows(),
            // A window is listed once it has drawn: [`Event::Drawn`] comes
            // with it, without asking.
            Backend::Wayland(_) => Ok(()),
        }
    }

    /// How much longer to wait for a new window's first frame over a screen
    /// rectangle in pixels. Wayland: our compositor tells the shell directly.
    pub fn undrawn_over(&self, rect: (i32, i32, u32, u32)) -> Option<std::time::Duration> {
        x11_or!(self, WindowProperties, None, |xd| xd.undrawn_over(rect))
    }

    /// Close a program window. Wayland: foreign-toplevel management.
    pub fn close(&self, window: u32) -> Result<()> {
        match &self.backend {
            Backend::X11(x) => x.close(window),
            Backend::Wayland(w) => w.close(window),
        }
    }

    /// Minimize a program window. Wayland: foreign-toplevel management.
    pub fn minimize(&self, window: u32) -> Result<()> {
        match &self.backend {
            Backend::X11(x) => x.minimize(window),
            Backend::Wayland(w) => w.minimize(window),
        }
    }

    /// Read an app-menu address property by name. X11 only; None on Wayland,
    /// where GTK has no standard global menu (docs/wayland-plan.md).
    pub fn window_menu_property(&self, window: u32, name: &str) -> Option<String> {
        x11_or!(self, WindowProperties, None, |xd| xd
            .window_text(window, name))
    }

    /// Watch layout/group changes. Wayland: the compositor's xkb keymap.
    pub fn watch_keyboard(&self) -> Result<()> {
        match &self.backend {
            Backend::X11(x) => x.watch_keyboard(),
            Backend::Wayland(_) => Ok(()),
        }
    }

    /// Layout names. Wayland: the compositor's xkb keymap.
    pub fn keyboard_layouts(&self) -> Vec<String> {
        match &self.backend {
            Backend::X11(x) => x.keyboard_layouts(),
            Backend::Wayland(w) => w.keyboard_layouts(),
        }
    }

    /// Current layout group. Wayland: the compositor's xkb keymap.
    pub fn keyboard_group(&self) -> u8 {
        match &self.backend {
            Backend::X11(x) => x.keyboard_group(),
            Backend::Wayland(w) => w.keyboard_group(),
        }
    }

    /// Select a layout group. Wayland: the compositor's xkb keymap.
    pub fn set_keyboard_group(&self, group: u8) -> Result<()> {
        match &self.backend {
            Backend::X11(x) => x.set_keyboard_group(group),
            Backend::Wayland(w) => w.set_keyboard_group(group),
        }
    }

    /// Pointer position on screen, in points.
    /// Wayland: our compositor tells the shell the pointer's position.
    pub fn pointer_position(&self) -> Option<(i16, i16)> {
        x11_or!(self, PointerPosition, None, |xd| xd.pointer_position())
    }

    /// Keep pointer events during an icon drag. Wayland: an implicit grab
    /// during the press or an xdg_popup grab.
    pub fn grab_pointer_for_drag(&self, window: u32) -> Result<bool> {
        match &self.backend {
            Backend::X11(x) => x.grab_pointer_for_drag(window),
            // The press itself keeps the pointer with the window until the
            // button is released.
            Backend::Wayland(_) => Ok(true),
        }
    }

    /// Release the drag's pointer grab. Wayland: finish the implicit or popup grab.
    pub fn ungrab_pointer(&self) -> Result<()> {
        match &self.backend {
            Backend::X11(x) => x.ungrab_pointer(),
            Backend::Wayland(_) => Ok(()),
        }
    }

    /// Hear about any window appearing or being restacked, and the screen
    /// changing size ([`Event::Mapped`], [`Event::Configure`]), so the lock
    /// screen can stay on top. Wayland: not needed — under
    /// `ext-session-lock-v1` nothing else is shown while locked.
    pub fn watch_stacking(&self) -> Result<()> {
        match &self.backend {
            Backend::X11(x) => x.watch_stacking(),
            Backend::Wayland(_) => Ok(()),
        }
    }

    /// Give the keyboard back to the active window after the lock screen
    /// had it. Wayland: the compositor restores focus when the lock ends.
    pub fn restore_focus(&self) -> Result<()> {
        match &self.backend {
            Backend::X11(x) => x.restore_focus(),
            Backend::Wayland(_) => Ok(()),
        }
    }

    /// A picture of the whole screen (the Apps window's blurred background).
    /// Wayland: our compositor renders it (screencopy).
    pub fn capture_screen(&self) -> Result<tiny_skia::Pixmap> {
        self.x11(Capability::ScreenCapture)?.capture_screen()
    }

    pub fn focus_overlay(&self, window: u32) -> Result<()> {
        self.x11(Capability::ScreenCapture)?.focus_overlay(window)
    }

    pub fn cursor(&self, window: u32, shape: mimshel_platform::Cursor) -> Result<()> {
        self.x11(Capability::ScreenCapture)?.cursor(window, shape)
    }

    pub fn focused(&self, window: u32) -> Result<bool> {
        self.x11(Capability::ScreenCapture)?.focused(window)
    }

    pub fn viewable(&self, window: u32) -> bool {
        x11_or!(self, ScreenCapture, false, |xd| xd.viewable(window))
    }

    /// Only windows with reliable image data should get a live preview.
    pub fn preview_sources(&self, windows: &[u32]) -> Vec<u32> {
        x11_or!(self, ScreenCapture, Vec::new(), |xd| xd
            .preview_sources(windows))
    }

    /// A picture of a window as it is on screen, for previews and tests.
    /// Wayland: our compositor renders the window (screencopy).
    pub fn capture_window(&self, window: u32) -> Option<tiny_skia::Pixmap> {
        x11_or!(self, ScreenCapture, None, |xd| xd.capture_window(window))
    }
}

/// A strip at a screen edge that reserves space. Positions and sizes are
/// in points. Wayland: a layer-shell surface with an exclusive zone.
pub enum Panel {
    X11(mimshel_x11::DockWindow),
    Wayland(mimshel_wayland::Panel),
}

impl Panel {
    /// Route Escape during an icon drag. Wayland uses layer-shell keyboard interactivity.
    pub fn drag_keyboard(&self, d: &Display, enabled: bool) -> Result<bool> {
        on_backend!(
            self,
            Panel,
            d,
            |p, x| p.drag_keyboard(x, enabled),
            p.drag_keyboard(x, enabled)
        )
    }

    pub fn id(&self) -> u32 {
        match self {
            Panel::X11(p) => p.id(),
            Panel::Wayland(p) => p.id(),
        }
    }

    pub fn show(&self, d: &Display) -> Result<()> {
        on_backend!(self, Panel, d, |p, x| p.show(x), p.show(x))
    }

    pub fn set_geometry(&self, d: &Display, x: i32, y: i32, w: u32, h: u32) -> Result<()> {
        on_backend!(
            self,
            Panel,
            d,
            |p, disp| p.set_geometry(disp, x, y, w, h),
            p.set_geometry(disp, x, y, w, h)
        )
    }

    /// Set the input region in panel-local points. Wayland: a surface input region.
    pub fn set_input(&self, d: &Display, rects: &[(i32, i32, u32, u32)]) -> Result<()> {
        on_backend!(
            self,
            Panel,
            d,
            |p, x| p.set_input(x, rects),
            p.set_input(x, rects)
        )
    }

    /// Reserve space from the screen's top over x_from..x_to, in points.
    /// Wayland: a layer-shell surface with an exclusive zone.
    pub fn reserve_top(&self, d: &Display, height: u32, x_from: u32, x_to: u32) -> Result<()> {
        on_backend!(
            self,
            Panel,
            d,
            |p, x| p.set_strut_top(x, height, x_from, x_to),
            p.reserve_top(x, height, x_from, x_to)
        )
    }

    /// Reserve space from the screen's bottom over x_from..x_to, in points.
    /// A height of 0 clears the reservation.
    /// Wayland: a layer-shell surface with an exclusive zone.
    pub fn reserve_bottom(&self, d: &Display, height: u32, x_from: u32, x_to: u32) -> Result<()> {
        on_backend!(
            self,
            Panel,
            d,
            |p, x| p.set_strut(x, height, x_from, x_to),
            p.reserve_bottom(x, height, x_from, x_to)
        )
    }

    /// Show only columns `x0..x1` of a whole-panel picture, in pixels.
    /// Wayland: update the surface buffer with damage for these columns.
    pub fn present_columns(&self, d: &Display, image: &impl Image, x0: u32, x1: u32) -> Result<()> {
        on_backend!(
            self,
            Panel,
            d,
            |p, x| p.present_columns(x, image, x0, x1),
            p.present_columns(x, image, x0, x1)
        )
    }

    /// Show a picture the size of the panel, in pixels.
    pub fn present(&self, d: &Display, image: &impl Image) -> Result<()> {
        on_backend!(
            self,
            Panel,
            d,
            |p, x| p.present(x, image),
            p.present(x, image)
        )
    }
}

/// An ordinary titled window ([`Display::create_app_window`]). Sizes and
/// positions are in points.
pub enum AppWindow {
    X11(mimshel_x11::AppWindow),
    Wayland(mimshel_wayland::AppWindow),
}

/// Calls the app window's own backend with the matching display; a window
/// and a display of different backends cannot meet (one display per
/// process), so that case answers `$none`.
macro_rules! on_window {
    ($w:expr, $d:expr, $none:expr, |$win:ident, $disp:ident| $body:expr) => {
        match ($w, &$d.backend) {
            (AppWindow::X11($win), Backend::X11($disp)) => $body,
            (AppWindow::Wayland($win), Backend::Wayland($disp)) => $body,
            _ => $none,
        }
    };
}

impl AppWindow {
    /// Wayland will need the compositor's shortcut inhibitor for this surface.
    pub fn capture_shortcut(&self, d: &Display, enable: bool) -> Result<bool> {
        let display = d.x11(Capability::ShortcutCapture)?;
        if let AppWindow::X11(w) = self {
            w.capture_shortcut(display, enable)
        } else {
            Ok(false)
        }
    }

    pub fn id(&self) -> u32 {
        match self {
            AppWindow::X11(w) => w.id(),
            AppWindow::Wayland(w) => w.id(),
        }
    }

    pub fn show(&self, d: &Display) -> Result<()> {
        on_window!(self, d, Err(NOT_ON_WAYLAND.into()), |w, x| w.show(x))
    }

    /// Let files be dropped on this window. Only a window whose part
    /// answers `Event::Dropped` asks for it: a drop nobody finishes leaves
    /// the source waiting and uses up one of the few pending-drop places.
    /// Wayland: nothing to switch on — a `wl_data_device` offer comes to
    /// any surface.
    pub fn accept_drops(&self, d: &Display) -> Result<()> {
        match (self, &d.backend) {
            (AppWindow::X11(w), Backend::X11(x)) => x.enable_drop(w.id()),
            (AppWindow::Wayland(w), Backend::Wayland(x)) => w.accept_drops(x),
            _ => Ok(()),
        }
    }

    pub fn set_title(&self, d: &Display, title: &str) -> Result<()> {
        on_window!(self, d, Err(NOT_ON_WAYLAND.into()), |w, x| w
            .set_title(x, title))
    }

    /// Change the size, keeping the position.
    pub fn resize(&self, d: &Display, size: (u32, u32)) -> Result<()> {
        on_window!(self, d, Err(NOT_ON_WAYLAND.into()), |w, x| w
            .resize(x, size))
    }

    pub fn size(&self, d: &Display) -> Option<(u32, u32)> {
        on_window!(self, d, None, |w, x| w.size(x))
    }

    /// The window's top-left corner on screen, in points. On Wayland a client
    /// does not know its window's position; it is known only to our own compositor.
    pub fn origin(&self, d: &Display) -> Option<(i16, i16)> {
        match (self, &d.backend) {
            (AppWindow::X11(w), Backend::X11(x)) => w.origin(x),
            _ => None,
        }
    }

    /// Show a picture the size of the window, in pixels.
    pub fn present(&self, d: &Display, image: &impl Image) -> Result<()> {
        on_window!(self, d, Err(NOT_ON_WAYLAND.into()), |w, x| w
            .present(x, image))
    }

    /// Update only `(x0, y0, x1, y1)` pixels of a whole-window picture.
    /// Wayland: update the surface buffer with damage for this rectangle.
    pub fn present_rect(
        &self,
        d: &Display,
        image: &impl Image,
        rect: (u32, u32, u32, u32),
    ) -> Result<()> {
        on_window!(self, d, Err(NOT_ON_WAYLAND.into()), |w, x| w
            .present_rect(x, image, rect))
    }

    pub fn destroy(&self, d: &Display) -> Result<()> {
        on_window!(self, d, Err(NOT_ON_WAYLAND.into()), |w, x| w.destroy(x))
    }
}

/// A transient shell popup ([`Display::create_popup`]). Positions and sizes
/// are in points. Wayland: menus use `xdg_popup` with a grab; panels and
/// full-screen overlays use layer-shell surfaces.
pub enum Popup {
    X11(mimshel_x11::Popup),
    Wayland(mimshel_wayland::Popup),
}

impl Popup {
    pub fn lock_background(&self) -> Option<Background> {
        match self {
            Self::X11(p) => Some(Background::X11(p.lock_background())),
            Self::Wayland(_) => None,
        }
    }

    pub fn id(&self) -> u32 {
        match self {
            Popup::X11(p) => p.id(),
            Popup::Wayland(p) => p.id(),
        }
    }

    /// Cover the screen and take keyboard focus while leaving gestures available.
    /// Wayland uses an exclusive layer-shell keyboard like the other launchers.
    pub fn show_fullscreen(&self, d: &Display) -> Result<()> {
        on_backend!(self, Popup, d, |p, disp| p.show_fullscreen(disp), {
            let (w, h) = disp.screen_size();
            p.show(disp, 0, 0, w, h)
        })
    }

    /// Show and take keyboard and pointer input. Wayland: a popup grab
    /// or input focus for a layer-shell surface.
    pub fn show(&self, d: &Display, x: i16, y: i16, w: u16, h: u16) -> Result<()> {
        on_backend!(
            self,
            Popup,
            d,
            |p, disp| p.show(disp, x, y, w, h),
            p.show(disp, x, y, w, h)
        )
    }

    /// Show above other windows without taking keyboard or pointer input.
    /// Wayland: a layer-shell surface without an input grab.
    pub fn show_passive(&self, d: &Display, x: i16, y: i16, w: u16, h: u16) -> Result<()> {
        on_backend!(
            self,
            Popup,
            d,
            |p, disp| p.show_passive(disp, x, y, w, h),
            p.show_passive(disp, x, y, w, h)
        )
    }

    /// Show over the whole screen and take the keyboard and the pointer for
    /// good: the lock screen. `false` — the keyboard could not be taken; the
    /// lock screen must then exit so its guard starts it again (CLAUDE.md
    /// lessons 1, 21). Wayland: an `ext-session-lock-v1` surface.
    pub fn show_lock(&self, d: &Display, w: u16, h: u16) -> Result<bool> {
        let x = d.x11(Capability::ScreenLock)?;
        match self {
            Popup::X11(p) => p.show_lock(x, w, h),
            Popup::Wayland(_) => Err(NOT_ON_WAYLAND.into()),
        }
    }

    /// Raise above every other window. Wayland: nothing to do — an overlay
    /// surface is above the windows as it is.
    pub fn raise(&self, d: &Display) -> Result<()> {
        match (self, &d.backend) {
            (Popup::X11(p), Backend::X11(x)) => p.raise(x),
            _ => Ok(()),
        }
    }

    /// Check the keyboard grab and take it back if another program took it;
    /// `true` — it is ours. Wayland: the session lock keeps input; always
    /// `true` there.
    pub fn regrab(&self, d: &Display) -> Result<bool> {
        let x = d.x11(Capability::ScreenLock)?;
        match self {
            Popup::X11(p) => p.regrab(x),
            Popup::Wayland(_) => Err(NOT_ON_WAYLAND.into()),
        }
    }

    /// Hide and release keyboard and pointer input. Wayland: dismiss the
    /// popup or overlay and release its input focus.
    pub fn hide(&self, d: &Display) -> Result<()> {
        on_backend!(self, Popup, d, |p, x| p.hide(x), p.hide(x))
    }

    /// Hide without changing keyboard or pointer input. Wayland: unmap
    /// the surface without changing another surface's focus.
    pub fn hide_passive(&self, d: &Display) -> Result<()> {
        on_backend!(self, Popup, d, |p, x| p.hide_passive(x), p.hide_passive(x))
    }

    /// Change the position and size. Wayland: configure the popup or layer surface
    /// through our compositor.
    pub fn set_geometry(&self, d: &Display, x: i16, y: i16, w: u16, h: u16) -> Result<()> {
        on_backend!(
            self,
            Popup,
            d,
            |p, disp| p.set_geometry(disp, x, y, w, h),
            p.set_geometry(disp, x, y, w, h)
        )
    }

    /// Let pointer input reach the surface below. Wayland: an empty input region.
    pub fn pass_through(&self, d: &Display) -> Result<()> {
        on_backend!(self, Popup, d, |p, x| p.pass_through(x), p.pass_through(x))
    }

    /// Update a rectangle of a full popup image, in screen pixels.
    pub fn present_rect(
        &self,
        d: &Display,
        image: &impl Image,
        rect: (u32, u32, u32, u32),
    ) -> Result<()> {
        on_backend!(
            self,
            Popup,
            d,
            |p, x| p.present_rect(x, image, rect),
            p.present_rect(x, image, rect)
        )
    }

    /// Update a picture at an offset in pixels. Wayland: surface buffer damage.
    pub fn present_at(&self, d: &Display, image: &impl Image, x: i32, y: i32) -> Result<()> {
        on_backend!(
            self,
            Popup,
            d,
            |p, xd| p.present_at(xd, image, x, y),
            p.present_at(xd, image, x, y)
        )
    }

    /// Show a picture the size of the popup, in pixels.
    pub fn present(&self, d: &Display, image: &impl Image) -> Result<()> {
        on_backend!(
            self,
            Popup,
            d,
            |p, x| p.present(x, image),
            p.present(x, image)
        )
    }
}

/// The clipboard owner lives independently of the capture UI.
pub fn serve_png(
    data: Vec<u8>,
    file: impl FnMut(&[u8]) -> Option<std::path::PathBuf>,
    ready: impl FnOnce() -> Result<()>,
) -> Result<()> {
    mimshel_x11::serve_png(data, file, ready)
}

/// Copy text to the clipboard, or the X11 PRIMARY selection when `primary`
/// is true. Wayland: `wl_data_device` or `zwp_primary_selection`, respectively.
pub fn copy_text(text: String, primary: bool) {
    mimshel_x11::copy_text(text, primary);
}

/// Read text from the clipboard, or the X11 PRIMARY selection when `primary`
/// is true. Wayland: `wl_data_device` or `zwp_primary_selection`, respectively.
pub fn clipboard_text(primary: bool) -> Option<String> {
    mimshel_x11::clipboard_text(primary)
}

/// Copy files. Wayland: `wl_data_device` with `text/uri-list` and
/// `x-special/gnome-copied-files` (including the cut flag).
pub fn copy_files(paths: Vec<std::path::PathBuf>, cut: bool) {
    mimshel_x11::copy_files(paths, cut);
}

/// Read files and the cut flag. Wayland: `wl_data_device` with `text/uri-list`
/// and `x-special/gnome-copied-files`.
pub fn clipboard_files() -> Option<(bool, Vec<std::path::PathBuf>)> {
    mimshel_x11::clipboard_files()
}

/// The wallpaper and icons layer. Wayland: layer-shell background layer.
pub enum Background {
    X11(mimshel_x11::DesktopWindow),
    Wayland(mimshel_wayland::Background),
}

pub struct MovieLayer(mimshel_x11::MovieLayer);

impl MovieLayer {
    pub fn id(&self) -> u32 {
        self.0.id()
    }
}

impl Background {
    /// Off-screen video buffer for the desktop renderer. Wayland uses the poster.
    pub fn movie_layer(&self, size: (u16, u16)) -> Option<MovieLayer> {
        match self {
            Self::X11(b) => b.movie_layer(size).ok().map(MovieLayer),
            Self::Wayland(_) => None,
        }
    }

    pub fn id(&self) -> u32 {
        match self {
            Background::X11(b) => b.id(),
            Background::Wayland(b) => b.id(),
        }
    }

    pub fn show(&self, d: &Display) -> Result<()> {
        on_backend!(self, Background, d, |b, x| b.show(x), b.show(x))
    }

    /// Over other programs' desktop windows (our icons on a video
    /// wallpaper). Wayland: nothing to do, there are no such windows.
    pub fn raise_over_others(&self, d: &Display) -> Result<()> {
        match (self, &d.backend) {
            (Background::X11(b), Backend::X11(x)) => b.remap(x),
            _ => Ok(()),
        }
    }

    pub fn present_layer(
        &self,
        d: &Display,
        layer: &MovieLayer,
        monitors: &[(i32, i32, u32, u32)],
    ) -> Result<()> {
        match (self, &d.backend) {
            (Self::X11(b), Backend::X11(x)) => b.present_layer(x, &layer.0, monitors),
            _ => Ok(()),
        }
    }

    pub fn present_movie(
        &self,
        d: &Display,
        frame: &[u8],
        size: (u16, u16),
        monitors: &[(i32, i32, u32, u32)],
    ) -> Result<()> {
        match (self, &d.backend) {
            (Self::X11(b), Backend::X11(x)) => b.present_movie(x, frame, size, monitors),
            _ => Ok(()),
        }
    }

    pub fn set_wallpaper(&self, d: &Display, image: &tiny_skia::Pixmap, movie: bool) -> Result<()> {
        on_backend!(
            self,
            Background,
            d,
            |b, x| b.set_layer(x, image, movie),
            b.set_wallpaper(x, image)
        )
    }

    pub fn update_many(&self, d: &Display, parts: &[(tiny_skia::Pixmap, i32, i32)]) -> Result<()> {
        let patches = parts.iter().map(|(image, x, y)| (image, *x, *y));
        on_backend!(
            self,
            Background,
            d,
            |b, disp| b.update_many(disp, patches),
            b.update_many(disp, patches)
        )
    }

    /// Update an area at an offset in pixels. Wayland: surface buffer damage.
    pub fn update(&self, d: &Display, image: &tiny_skia::Pixmap, x: i32, y: i32) -> Result<()> {
        on_backend!(
            self,
            Background,
            d,
            |b, disp| b.update(disp, image, x, y),
            b.update(disp, image, x, y)
        )
    }
}

/// Rubber-band selection drawing over the desktop: an XRender picture with
/// XFixes shaping. An optional acceleration that exists on X11 only; without
/// it (always on Wayland) the desktop draws the band as a picture.
pub struct SelectionOverlay(mimshel_x11::SelectionRenderer);

impl SelectionOverlay {
    pub fn new(d: &Display, window: u32) -> Option<Self> {
        match &d.backend {
            Backend::X11(x) => mimshel_x11::SelectionRenderer::new(x, window).map(Self),
            Backend::Wayland(_) => None,
        }
    }

    pub fn paint(&mut self, d: &Display, rect: (f32, f32, f32, f32)) -> Result<()> {
        match &d.backend {
            Backend::X11(x) => self.0.paint(x, rect),
            Backend::Wayland(_) => Err(NOT_ON_WAYLAND.into()),
        }
    }

    pub fn reset(&mut self, d: &Display) -> Result<()> {
        match &d.backend {
            Backend::X11(x) => self.0.reset(x),
            Backend::Wayland(_) => Err(NOT_ON_WAYLAND.into()),
        }
    }
}

/// Points to pixels the system asks for, when the config does not say:
/// from `Xft.dpi` (xfsettingsd sets it from Xfce's settings), else 1.
/// Wayland: the output's scale from our compositor.
pub fn system_scale() -> f32 {
    mimshel_x11::xft_dpi().map_or(1.0, mimshel_x11::scale_for_dpi)
}

/// A quiet second connection that only waits for the display server to go
/// away (the session ended); the guard exits then (CLAUDE.md lesson 17).
/// Wayland: the compositor's socket closing.
pub struct ServerWatch(mimshel_x11::ServerWatch);

impl ServerWatch {
    pub fn connect() -> Result<Self> {
        Ok(Self(mimshel_x11::ServerWatch::connect()?))
    }

    /// Returns when the connection is gone.
    pub fn wait_closed(self) {
        self.0.wait_closed();
    }
}

#[cfg(test)]
mod tests {
    use super::{Capability, WAYLAND_LACKS};

    /// The capabilities named by the door calls that answer "nothing" on
    /// Wayland are exactly the ones [`WAYLAND_LACKS`] lists. Claiming a
    /// capability whose call does nothing would offer a dead control;
    /// leaving one listed after its calls got their Wayland side would hide
    /// a working one.
    #[test]
    fn wayland_lacks_what_its_calls_say() {
        let source = include_str!("platform.rs");
        let door = source.split("#[cfg(test)]").next().unwrap();
        let mut named: Vec<String> = Vec::new();
        let mut note = |rest: &str| {
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric())
                .collect();
            if !named.contains(&name) {
                named.push(name);
            }
        };
        // `x11_or!(display, Capability, …)`: the second argument.
        for call in door.split("x11_or!(").skip(1) {
            let Some((first, rest)) = call.split_once(',') else {
                continue;
            };
            // The macro's own definition and its description.
            if first.contains('$') || first.contains('`') {
                continue;
            }
            note(rest.trim_start());
        }
        // `.x11(Capability::Name)`.
        for call in door.split(".x11(Capability::").skip(1) {
            note(call);
        }
        named.sort();
        let mut listed: Vec<String> = WAYLAND_LACKS.iter().map(|c| format!("{c:?}")).collect();
        listed.sort();
        assert_eq!(named, listed);
        for capability in WAYLAND_LACKS {
            assert!(Capability::ALL.contains(capability));
        }
    }

    /// Only this file reaches a backend, X11 or Wayland; every other file of
    /// the program goes through the door.
    #[test]
    fn only_the_door_names_the_backend() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut offenders = Vec::new();
        for entry in std::fs::read_dir(&src).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_some_and(|e| e == "rs")
                && path.file_name().is_some_and(|n| n != "platform.rs")
            {
                let text = std::fs::read_to_string(&path).unwrap();
                if ["mimshel_x11", "mimshel_wayland"]
                    .iter()
                    .any(|backend| text.contains(backend))
                {
                    offenders.push(path);
                }
            }
        }
        assert!(
            offenders.is_empty(),
            "a backend used past the door: {offenders:?}"
        );
    }
}
