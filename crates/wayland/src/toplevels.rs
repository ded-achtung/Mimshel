//! Other programs' windows, as the compositor tells a privileged client
//! through `wlr-foreign-toplevel-management`: the list, titles, app ids,
//! which one is active, and requests to activate, minimize and close one.
//! This is what the dock and the menu bar know about windows on X11 from the
//! window manager's root window properties.
//!
//! The compositor sends a window's details one by one and then `done`; the
//! details are kept aside until `done`, so the program never sees half of a
//! change, and hears of a window only once it is complete.

use mimshel_platform::{Event, Property, WindowInfo};
use wayland_client::protocol::wl_seat;
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::{
    self as handle, ZwlrForeignToplevelHandleV1,
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::{
    self as manager, ZwlrForeignToplevelManagerV1,
};

use crate::State;
use mimshel_shell_protocol::client::mimshel_active_frame_v1::{self, MimshelActiveFrameV1};

/// The window id that stands for the whole screen in events about the
/// desktop's state (the window list, the active window), as the root window
/// does on X11. Our own surfaces are numbered from 1.
pub const SCREEN: u32 = 0;

/// Other programs' windows are numbered from here, apart from our own
/// surfaces: one program cannot have a thousand million surfaces.
const FIRST: u32 = 0x4000_0000;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Details {
    title: String,
    app_id: String,
    maximized: bool,
    minimized: bool,
    activated: bool,
}

struct Toplevel {
    id: u32,
    handle: ZwlrForeignToplevelHandleV1,
    /// What the program has been told about.
    known: Details,
    /// What the compositor has sent since the last `done`.
    pending: Details,
    /// The first `done` has come: the window is in the list.
    listed: bool,
}

#[derive(Default)]
pub(crate) struct Toplevels {
    /// `None` — the compositor does not offer the protocol to us.
    manager: Option<ZwlrForeignToplevelManagerV1>,
    list: Vec<Toplevel>,
    made: u32,
}

impl Toplevels {
    pub(crate) fn new(manager: Option<ZwlrForeignToplevelManagerV1>) -> Self {
        Self {
            manager,
            ..Self::default()
        }
    }

    /// Whether the compositor tells us about other programs' windows.
    pub(crate) fn available(&self) -> bool {
        self.manager.is_some()
    }

    fn listed(&self) -> impl Iterator<Item = &Toplevel> {
        self.list.iter().filter(|t| t.listed)
    }

    /// The windows in the order they appeared.
    pub(crate) fn ids(&self) -> Vec<u32> {
        self.listed().map(|t| t.id).collect()
    }

    pub(crate) fn info(&self, id: u32) -> Option<WindowInfo> {
        let top = self.listed().find(|t| t.id == id)?;
        Some(WindowInfo {
            id,
            // Wayland has one name for a program's windows, the app id; it
            // is what X11 calls the class, and stands for the instance too.
            instance: top.known.app_id.clone(),
            class: top.known.app_id.clone(),
            title: top.known.title.clone(),
            // Not told to clients. The dock then matches by the app id.
            pid: None,
            minimized: top.known.minimized,
            maximized: top.known.maximized,
        })
    }

    /// The window the compositor calls active.
    pub(crate) fn active(&self) -> Option<u32> {
        self.listed().find(|t| t.known.activated).map(|t| t.id)
    }

    fn handle(&self, id: u32) -> Option<&ZwlrForeignToplevelHandleV1> {
        self.listed().find(|t| t.id == id).map(|t| &t.handle)
    }

    /// Ask the compositor to bring the window forward (and out of the
    /// minimized state) for the user at `seat`.
    pub(crate) fn activate(&self, id: u32, seat: &wl_seat::WlSeat) {
        if let Some(handle) = self.handle(id) {
            handle.activate(seat);
        }
    }

    pub(crate) fn minimize(&self, id: u32) {
        if let Some(handle) = self.handle(id) {
            handle.set_minimized();
        }
    }

    pub(crate) fn close(&self, id: u32) {
        if let Some(handle) = self.handle(id) {
            handle.close();
        }
    }

    /// A window was announced: its details follow.
    fn add(&mut self, handle: ZwlrForeignToplevelHandleV1) {
        let id = FIRST.wrapping_add(self.made);
        self.made = self.made.wrapping_add(1);
        self.list.push(Toplevel {
            id,
            handle,
            known: Details::default(),
            pending: Details::default(),
            listed: false,
        });
    }

    fn pending(&mut self, handle: &ZwlrForeignToplevelHandleV1) -> Option<&mut Details> {
        self.list
            .iter_mut()
            .find(|t| &t.handle == handle)
            .map(|t| &mut t.pending)
    }

    /// `done`: what was sent becomes what is known. The events to hand to
    /// the program for the difference.
    fn commit(&mut self, handle: &ZwlrForeignToplevelHandleV1) -> Vec<Event> {
        let Some(top) = self.list.iter_mut().find(|t| &t.handle == handle) else {
            return Vec::new();
        };
        let before = std::mem::replace(&mut top.known, top.pending.clone());
        let (id, now) = (top.id, &top.known);
        let mut events = Vec::new();
        let screen = |what| Event::Property {
            window: SCREEN,
            what,
        };
        let own = |what| Event::Property { window: id, what };
        if !top.listed {
            top.listed = true;
            events.push(screen(Property::ClientList));
            // Listed means mapped: the window has drawn.
            events.push(Event::Drawn { window: id });
            if now.activated {
                events.push(screen(Property::ActiveWindow));
            }
            return events;
        }
        if before.title != now.title {
            events.push(own(Property::Title));
        }
        if before.app_id != now.app_id {
            events.push(own(Property::Class));
        }
        if (before.minimized, before.maximized) != (now.minimized, now.maximized) {
            events.push(own(Property::State));
        }
        if before.activated != now.activated {
            events.push(screen(Property::ActiveWindow));
        }
        events
    }

    /// The window is gone.
    fn remove(&mut self, handle: &ZwlrForeignToplevelHandleV1) -> Vec<Event> {
        let Some(at) = self.list.iter().position(|t| &t.handle == handle) else {
            return Vec::new();
        };
        let top = self.list.remove(at);
        top.handle.destroy();
        if !top.listed {
            return Vec::new();
        }
        let mut events = vec![Event::Property {
            window: SCREEN,
            what: Property::ClientList,
        }];
        if top.known.activated {
            events.push(Event::Property {
                window: SCREEN,
                what: Property::ActiveWindow,
            });
        }
        events
    }
}

/// The states in a `state` event: an array of 32-bit numbers.
fn states(bytes: &[u8]) -> impl Iterator<Item = u32> + '_ {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| u32::from_ne_bytes(*c))
}

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &ZwlrForeignToplevelManagerV1,
        event: manager::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            manager::Event::Toplevel { toplevel } => state.toplevels.add(toplevel),
            // The compositor stopped telling: what is listed stays as it
            // was until each window is closed in its turn.
            manager::Event::Finished => state.toplevels.manager = None,
            _ => {}
        }
    }

    wayland_client::event_created_child!(State, ZwlrForeignToplevelManagerV1, [
        manager::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        proxy: &ZwlrForeignToplevelHandleV1,
        event: handle::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            handle::Event::Title { title } => {
                if let Some(details) = state.toplevels.pending(proxy) {
                    details.title = title;
                }
            }
            handle::Event::AppId { app_id } => {
                if let Some(details) = state.toplevels.pending(proxy) {
                    details.app_id = app_id;
                }
            }
            handle::Event::State { state: bytes } => {
                if let Some(details) = state.toplevels.pending(proxy) {
                    let has =
                        |wanted: handle::State| states(&bytes).any(|s| s == u32::from(wanted));
                    details.maximized = has(handle::State::Maximized);
                    details.minimized = has(handle::State::Minimized);
                    details.activated = has(handle::State::Activated);
                }
            }
            handle::Event::Done => {
                let events = state.toplevels.commit(proxy);
                state.events.extend(events);
            }
            handle::Event::Closed => {
                let events = state.toplevels.remove(proxy);
                state.events.extend(events);
            }
            _ => {}
        }
    }
}

impl Dispatch<MimshelActiveFrameV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &MimshelActiveFrameV1,
        event: mimshel_active_frame_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let mimshel_active_frame_v1::Event::Geometry {
            x,
            y,
            width,
            height,
        } = event
        else {
            return;
        };
        let frame = (width > 0 && height > 0).then_some((x, y, width, height));
        if state.active_frame != frame {
            state.active_frame = frame;
            if let Some(window) = state.toplevels.active() {
                state.events.push_back(Event::Configure { window });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_are_read_as_numbers() {
        let bytes: Vec<u8> = [0u32, 2].iter().flat_map(|n| n.to_ne_bytes()).collect();
        assert_eq!(states(&bytes).collect::<Vec<_>>(), [0, 2]);
        // A cut-off array is read as far as it is whole.
        assert_eq!(states(&bytes[..6]).collect::<Vec<_>>(), [0]);
        assert_eq!(states(&[]).count(), 0);
    }
}
