//! Dragging files between programs (`wl_data_device`), with the same face
//! towards the shell's parts as the X11 backend has.
//!
//! **Out.** A part starts a drag from one of its windows and then, on X11,
//! keeps hearing the pointer: it asks what is under it on every motion and
//! ends the drag on release. On Wayland the compositor takes the pointer
//! for the whole drag, so the part is told the same things in other words:
//! while the drag is over the window it started from, the data device's
//! motions come to it as [`Event::Motion`]; when it leaves, one motion off
//! the window; when the button is released — wherever — one
//! [`Event::Release`]. The window the drag started from never takes the
//! offer itself: a release there is the part's own business (icons moved on
//! the desktop), as it is on X11.
//!
//! **In.** Files dragged over a window that takes drops come as
//! [`Event::DropHover`]; a drop is read off the wire on a thread of its own
//! and comes as [`Event::Dropped`] once the list of files is whole, so the
//! part can take the paths at once.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use mimshel_platform::{DragTarget, Event};
use smithay_client_toolkit::data_device_manager::data_device::{DataDevice, DataDeviceHandler};
use smithay_client_toolkit::data_device_manager::data_offer::{DataOfferHandler, DragOffer};
use smithay_client_toolkit::data_device_manager::data_source::{DataSourceHandler, DragSource};
use smithay_client_toolkit::data_device_manager::{DataDeviceManagerState, WritePipe};
use wayland_client::protocol::wl_data_device::WlDataDevice;
use wayland_client::protocol::wl_data_device_manager::DndAction;
use wayland_client::protocol::wl_data_source::WlDataSource;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, QueueHandle};

use crate::{Display, State, lock};

/// What a list of files is called on the wire.
const URI_LIST: &str = "text/uri-list";

/// Where the pointer is put, in window points, to say "off the window".
const AWAY: (i16, i16) = (-1, -1);

/// A drag that started in one of our windows.
struct Out {
    /// Kept until the compositor says the drag is over: letting go of the
    /// source cancels the drag.
    _source: DragSource,
    uris: String,
    /// The window the drag started from.
    origin: u32,
    /// The pointer is over that window (the part handles a release itself).
    over_origin: bool,
    /// Whoever is under the pointer said it takes the files.
    accepted: bool,
    /// The files were dropped on somebody.
    dropped: bool,
    /// The part has been told the button is up.
    released: bool,
    /// Where the pointer last was over the origin.
    last: (i16, i16),
}

/// A drop whose files have been read: what the part is told and given.
struct Arrived {
    ticket: u64,
    window: u32,
    at: (i16, i16),
    moving: bool,
    paths: Vec<PathBuf>,
}

/// What the threads that read drops share with the connection.
#[derive(Default)]
pub(crate) struct Reading {
    arrived: Mutex<Vec<Arrived>>,
    /// How many drops are being read: the thread that waits for events
    /// looks in more often meanwhile.
    busy: AtomicUsize,
}

#[derive(Default)]
pub(crate) struct Dnd {
    /// `None` — the compositor has no data device manager.
    manager: Option<DataDeviceManagerState>,
    device: Option<DataDevice>,
    /// The serial of the last button press: a drag must name the press it
    /// grew out of.
    pub(crate) press: Option<u32>,
    out: Option<Out>,
    /// The window files from somewhere are being dragged over.
    incoming: Option<u32>,
    /// Dropped offers, until the part says how the drop went.
    offers: HashMap<u64, DragOffer>,
    paths: HashMap<u64, Vec<PathBuf>>,
    tickets: u64,
    reading: Arc<Reading>,
}

impl Dnd {
    pub(crate) fn new(manager: Option<DataDeviceManagerState>) -> Self {
        Self {
            manager,
            ..Self::default()
        }
    }

    /// The seat's data device, once the seat is known.
    pub(crate) fn attach(
        &mut self,
        qh: &QueueHandle<State>,
        seat: &wayland_client::protocol::wl_seat::WlSeat,
    ) {
        if self.device.is_none()
            && let Some(manager) = &self.manager
        {
            self.device = Some(manager.get_data_device(qh, seat));
        }
    }

    /// A drag of ours has the pointer: its window hears no pointer events,
    /// and "the pointer left" must not look like the end of the drag.
    pub(crate) fn dragging(&self) -> bool {
        self.out.as_ref().is_some_and(|out| !out.released)
    }

    /// Whether drops are being read (see [`Reading::busy`]).
    pub(crate) fn busy(&self) -> bool {
        self.reading.busy.load(Ordering::SeqCst) > 0
    }

    /// The drops that have been read since the last look, as events.
    pub(crate) fn arrived(&mut self) -> Vec<Event> {
        let arrived = std::mem::take(&mut *lock(&self.reading.arrived));
        arrived
            .into_iter()
            .map(|drop| {
                self.paths.insert(drop.ticket, drop.paths);
                Event::Dropped {
                    window: drop.window,
                    x: drop.at.0,
                    y: drop.at.1,
                    moving: drop.moving,
                    ticket: drop.ticket,
                }
            })
            .collect()
    }

    /// Tell the part once that the button is up.
    fn release(&mut self) -> Option<Event> {
        let out = self.out.as_mut()?;
        if std::mem::replace(&mut out.released, true) {
            return None;
        }
        let (x, y) = if out.over_origin { out.last } else { AWAY };
        Some(Event::Release {
            window: out.origin,
            x,
            y,
            button: 1,
        })
    }
}

fn point(x: f64, y: f64) -> (i16, i16) {
    (x.floor() as i16, y.floor() as i16)
}

impl Display {
    /// Start dragging `paths` out of `window`. The drag grows out of the
    /// last button press; without one the compositor ignores it and the
    /// part goes on by itself, inside its own window.
    pub fn drag_begin(&self, window: u32, paths: &[PathBuf]) {
        let mut guard = lock(&self.state);
        let state = &mut *guard;
        let origin = state
            .windows
            .iter()
            .find(|w| w.id == window)
            .map(|w| w.surface().clone());
        let (Some(manager), Some(device), Some(origin), Some(serial)) = (
            &state.dnd.manager,
            &state.dnd.device,
            origin,
            state.dnd.press,
        ) else {
            return;
        };
        let source = manager.create_drag_and_drop_source(
            &self.qh,
            [URI_LIST],
            DndAction::Copy | DndAction::Move,
        );
        source.start_drag(device, &origin, None, serial);
        state.dnd.out = Some(Out {
            _source: source,
            uris: mimshel_core::uri::uri_list(paths),
            origin: window,
            over_origin: true,
            accepted: false,
            dropped: false,
            released: false,
            last: (0, 0),
        });
        drop(guard);
        let _ = self.conn.flush();
    }

    /// What the dragged files are over: the window they came from
    /// ([`DragTarget::Own`]) or another program, which takes them or not.
    /// The compositor follows the pointer, so the coordinates are not
    /// needed; nor can the kind of drop be changed once the drag is on, so
    /// both copying and moving stay offered whatever `copy` says.
    pub fn drag_motion(&self, _x: i16, _y: i16, _copy: bool) -> DragTarget {
        match &lock(&self.state).dnd.out {
            Some(out) if !out.released && !out.over_origin => DragTarget::App {
                accepts: out.accepted,
            },
            _ => DragTarget::Own,
        }
    }

    pub fn drag_cancel(&self) {
        let mut state = lock(&self.state);
        if state.dnd.out.as_ref().is_some_and(|out| !out.dropped) {
            state.dnd.out = None;
        }
    }

    /// The button is up: where the files went.
    pub fn drag_end(&self) -> DragTarget {
        let mut state = lock(&self.state);
        let Some(out) = &state.dnd.out else {
            return DragTarget::Own;
        };
        let over = if out.over_origin {
            DragTarget::Own
        } else if out.dropped {
            DragTarget::App { accepts: true }
        } else {
            DragTarget::Nothing
        };
        // A drop that somebody took is not over until the files are read:
        // the source stays for `dnd_finished`. Anything else ends here.
        if !out.dropped {
            state.dnd.out = None;
        }
        over
    }

    /// The files of drop `ticket` ([`Event::Dropped`]).
    pub fn take_drop(&self, ticket: u64) -> Vec<PathBuf> {
        lock(&self.state)
            .dnd
            .paths
            .remove(&ticket)
            .unwrap_or_default()
    }

    /// The drop is carried out as a copy although a move was agreed. The
    /// source of a Wayland drag does nothing to its files itself for a list
    /// of addresses, so there is nothing to tell it.
    pub fn drop_copied(&self, _ticket: u64) {}

    /// The part is done with drop `ticket`: tell the source and let go of
    /// the offer.
    pub fn finish_drop(&self, ticket: u64, success: bool) {
        let mut state = lock(&self.state);
        state.dnd.paths.remove(&ticket);
        if let Some(offer) = state.dnd.offers.remove(&ticket) {
            if success {
                offer.finish();
            }
            offer.destroy();
        }
        drop(state);
        let _ = self.conn.flush();
    }
}

impl State {
    /// The offer of the drag that is over one of our windows.
    fn drag_offer(&self) -> Option<DragOffer> {
        self.dnd.device.as_ref()?.data().drag_offer()
    }

    fn takes_drops(&self, window: u32) -> bool {
        self.windows.iter().any(|w| w.id == window && w.drops)
    }
}

/// Take both kinds of drop and prefer a move when the source offers one, as
/// a file manager does; the part decides in the end (another disk — a copy).
fn agree(offer: &DragOffer) {
    let prefer = if offer.source_actions.contains(DndAction::Move) {
        DndAction::Move
    } else {
        DndAction::Copy
    };
    offer.set_actions(DndAction::Copy | DndAction::Move, prefer);
}

/// Take nothing from this drag. Said in both ways: the compositor tells
/// the source only about the kind of drop agreed, so without "no kind at
/// all" the source would go on believing the last window that said yes.
fn refuse(offer: &DragOffer) {
    offer.accept_mime_type(offer.serial, None);
    offer.set_actions(DndAction::empty(), DndAction::empty());
}

impl DataDeviceHandler for State {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataDevice,
        x: f64,
        y: f64,
        surface: &WlSurface,
    ) {
        let (Some(window), Some(offer)) = (self.id_of(surface), self.drag_offer()) else {
            return;
        };
        let (x, y) = point(x, y);
        if let Some(out) = &mut self.dnd.out
            && out.origin == window
            && !out.released
        {
            // Home again: not a target, the part moves its own things.
            refuse(&offer);
            out.over_origin = true;
            out.last = (x, y);
            self.events.push_back(Event::Motion { window, x, y });
            return;
        }
        let files = offer.with_mime_types(|mimes| mimes.iter().any(|m| m == URI_LIST));
        if !files || !self.takes_drops(window) {
            refuse(&offer);
            return;
        }
        offer.accept_mime_type(offer.serial, Some(URI_LIST.to_string()));
        agree(&offer);
        self.dnd.incoming = Some(window);
        self.events.push_back(Event::DropHover { window, x, y });
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        if let Some(window) = self.dnd.incoming.take() {
            self.events.push_back(Event::DropLeave { window });
        }
        if let Some(out) = &mut self.dnd.out
            && out.over_origin
            && !out.released
        {
            out.over_origin = false;
            let (x, y) = AWAY;
            let window = out.origin;
            self.events.push_back(Event::Motion { window, x, y });
        }
    }

    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, x: f64, y: f64) {
        let (x, y) = point(x, y);
        if let Some(window) = self.dnd.incoming {
            self.events.push_back(Event::DropHover { window, x, y });
        } else if let Some(out) = &mut self.dnd.out
            && out.over_origin
            && !out.released
        {
            out.last = (x, y);
            let window = out.origin;
            self.events.push_back(Event::Motion { window, x, y });
        }
    }

    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}

    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        let (Some(window), Some(offer)) = (self.dnd.incoming.take(), self.drag_offer()) else {
            return;
        };
        self.dnd.tickets += 1;
        let ticket = self.dnd.tickets;
        let at = point(offer.x, offer.y);
        let moving = offer.selected_action == DndAction::Move;
        let pipe = offer.receive(URI_LIST.to_string());
        self.dnd.offers.insert(ticket, offer);
        let Ok(mut pipe) = pipe else {
            // Nothing to read: the part hears of a drop without files and
            // finishes it as failed.
            self.dnd.paths.insert(ticket, Vec::new());
            self.events.push_back(Event::Dropped {
                window,
                x: at.0,
                y: at.1,
                moving,
                ticket,
            });
            return;
        };
        // The source writes when it gets round to it, possibly never: not
        // on the thread that reads the connection.
        let reading = self.dnd.reading.clone();
        reading.busy.fetch_add(1, Ordering::SeqCst);
        std::thread::spawn(move || {
            let mut text = String::new();
            let _ = pipe.read_to_string(&mut text);
            lock(&reading.arrived).push(Arrived {
                ticket,
                window,
                at,
                moving,
                paths: mimshel_core::uri::paths_of_uri_list(&text),
            });
            reading.busy.fetch_sub(1, Ordering::SeqCst);
        });
    }
}

impl DataOfferHandler for State {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        offer: &mut DragOffer,
        _: DndAction,
    ) {
        // The source's kinds of drop may come after the pointer has entered.
        if self.dnd.incoming.is_some() {
            agree(offer);
        }
    }

    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
}

impl DataSourceHandler for State {
    /// Not every compositor passes this on (ours does not): whether the
    /// files are taken is read from the kind of drop agreed, in `action`.
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        _: Option<String>,
    ) {
    }

    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        mime: String,
        mut pipe: WritePipe,
    ) {
        let Some(out) = &self.dnd.out else {
            return;
        };
        if mime != URI_LIST {
            return;
        }
        // The reader may be slow or gone: not on this thread.
        let uris = out.uris.clone();
        std::thread::spawn(move || {
            let _ = pipe.write_all(uris.as_bytes());
        });
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {
        // Released over nothing that takes the files — or over the window
        // the drag came from, which is the part's own business.
        if let Some(event) = self.dnd.release() {
            self.events.push_back(event);
        } else {
            self.dnd.out = None;
        }
    }

    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {
        if let Some(out) = &mut self.dnd.out {
            out.dropped = true;
        }
        if let Some(event) = self.dnd.release() {
            self.events.push_back(event);
        }
    }

    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {
        // The files have been read: the source can go.
        if self.dnd.out.as_ref().is_some_and(|out| out.released) {
            self.dnd.out = None;
        }
    }

    /// The kind of drop the compositor has matched between us and whoever
    /// is under the pointer: none — the files are not taken there.
    fn action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        action: DndAction,
    ) {
        if let Some(out) = &mut self.dnd.out {
            out.accepted = !action.is_empty();
        }
    }
}

smithay_client_toolkit::delegate_data_device!(State);
