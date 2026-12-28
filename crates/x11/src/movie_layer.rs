//! A native video sink paints into an off-screen child of our desktop.
//! The child never joins the root stack. XComposite keeps its pixels in
//! a server-side pixmap read by the same renderer as the FFmpeg fallback.
use crate::{DesktopWindow, Result};
use x11rb::connection::Connection;
use x11rb::protocol::composite::{ConnectionExt as _, Redirect};
use x11rb::protocol::xproto::{
    AtomEnum, ConnectionExt as _, CreateWindowAux, PropMode, Window, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

pub struct MovieLayer {
    // All resources on this connection disappear with the player, even if a
    // plugin fails before the first frame or a new file replaces this one.
    _conn: RustConnection,
    window: Window,
    pub(crate) pixmap: u32,
    pub(crate) visual: u32,
    pub(crate) size: (u16, u16),
}

impl DesktopWindow {
    pub fn movie_layer(&self, size: (u16, u16)) -> Result<MovieLayer> {
        let (w, h) = size;
        let x = -i16::try_from(w)?;
        let y = -i16::try_from(h)?;
        let (conn, screen) = RustConnection::connect(None)?;
        let root = &conn.setup().roots[screen];
        let visual = root.root_visual;
        if w == 0 || h == 0 || root.root_depth != 24 {
            return Err("Missing RGB video target".into());
        }
        let version = conn.composite_query_version(0, 4)?.reply()?;
        if version.major_version == 0 && version.minor_version < 2 {
            return Err("Composite 0.2 or newer required".into());
        }
        let window = conn.generate_id()?;
        conn.create_window(
            24,
            window,
            self.id(),
            x,
            y,
            w,
            h,
            0,
            WindowClass::INPUT_OUTPUT,
            visual,
            &CreateWindowAux::new()
                .colormap(root.default_colormap)
                .border_pixel(0)
                .background_pixel(0),
        )?
        .check()?;
        conn.change_property8(
            PropMode::REPLACE,
            window,
            AtomEnum::WM_CLASS,
            AtomEnum::STRING,
            b"mimshel-video\0Mimshel\0",
        )?;
        conn.composite_redirect_window(window, Redirect::MANUAL)?
            .check()?;
        conn.map_window(window)?.check()?;
        let pixmap = conn.generate_id()?;
        conn.composite_name_window_pixmap(window, pixmap)?.check()?;
        Ok(MovieLayer {
            _conn: conn,
            window,
            pixmap,
            visual,
            size,
        })
    }
}

impl MovieLayer {
    pub fn id(&self) -> Window {
        self.window
    }
}
