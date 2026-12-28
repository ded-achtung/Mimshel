//! Window snapshots in X11 sessions with and without redirection.

use crate::Display;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt as _, MapState, Window, WindowClass};
use x11rb::rust_connection::RustConnection;

/// The running compositor may disagree with Xfconf (command line override,
/// startup failure or a different compositor). None means no usable answer.
pub fn compositing_active() -> Option<bool> {
    let (conn, screen) = RustConnection::connect(None).ok()?;
    active(&conn, screen)
}

fn active(conn: &RustConnection, screen: usize) -> Option<bool> {
    let name = format!("_NET_WM_CM_S{screen}");
    let atom = conn
        .intern_atom(true, name.as_bytes())
        .ok()?
        .reply()
        .ok()?
        .atom;
    if atom == x11rb::NONE {
        return Some(false);
    }
    Some(conn.get_selection_owner(atom).ok()?.reply().ok()?.owner != x11rb::NONE)
}

impl Display {
    /// Which windows can be captured for this preview? Never infer occlusion
    /// from pixel colours. The selection can change while the shell is running.
    pub fn preview_sources(&self, windows: &[Window]) -> Vec<Window> {
        let screens = &self.conn.setup().roots;
        if screens
            .iter()
            .position(|s| s.root == self.root)
            .and_then(|i| active(&self.conn, i))
            == Some(true)
        {
            return windows.to_vec();
        }
        self.unobscured(windows).unwrap_or_default()
    }

    fn unobscured(&self, windows: &[Window]) -> Option<Vec<Window>> {
        // Query root children rather than EWMH clients: this includes popups,
        // frame decorations and panels. Batch replies once for the whole row.
        let stack = self.conn.query_tree(self.root).ok()?.reply().ok()?.children;
        let requests: Vec<_> = stack
            .iter()
            .map(|&id| {
                (
                    id,
                    self.conn.get_window_attributes(id),
                    self.conn.get_geometry(id),
                )
            })
            .collect();
        let mut visible = Vec::new();
        for (id, attrs, geo) in requests {
            let Some(attrs) = attrs.ok().and_then(|c| c.reply().ok()) else {
                continue;
            };
            if attrs.map_state != MapState::VIEWABLE || attrs.class == WindowClass::INPUT_ONLY {
                continue;
            }
            let Some(g) = geo.ok().and_then(|c| c.reply().ok()) else {
                continue;
            };
            let border = 2 * i32::from(g.border_width);
            let (x, y) = (i32::from(g.x), i32::from(g.y));
            visible.push((
                id,
                x,
                y,
                x + i32::from(g.width) + border,
                y + i32::from(g.height) + border,
            ));
        }
        let (width, height) = self.screen_pixels();
        let clear = |&id: &Window| -> Option<Window> {
            // A reparenting WM places a frame, not the client, on the root.
            let mut frame = id;
            for _ in 0..16 {
                if visible.iter().any(|r| r.0 == frame) {
                    break;
                }
                frame = self.conn.query_tree(frame).ok()?.reply().ok()?.parent;
                if frame == self.root || frame == x11rb::NONE {
                    return None;
                }
            }
            let index = visible.iter().position(|r| r.0 == frame)?;
            let g = self.conn.get_geometry(id).ok()?.reply().ok()?;
            let pos = self
                .conn
                .translate_coordinates(id, self.root, 0, 0)
                .ok()?
                .reply()
                .ok()?;
            let (x, y) = (i32::from(pos.dst_x), i32::from(pos.dst_y));
            let (right, bottom) = (x + i32::from(g.width), y + i32::from(g.height));
            if x < 0 || y < 0 || right > i32::from(width) || bottom > i32::from(height) {
                return None;
            }
            (!visible[index + 1..]
                .iter()
                .any(|&(_, l, t, r, b)| x < r && y < b && l < right && t < bottom))
            .then_some(id)
        };
        Some(windows.iter().filter_map(clear).collect())
    }
}
