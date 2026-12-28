//! Only the shell needs the active window's bounds for its dock.
//! Keep this separate from foreign-toplevel so dragging a window does not
//! resend its metadata or expose screen positions to ordinary clients.

use super::*;
use mimshel_shell_protocol::server::mimshel_active_frame_v1::{self, MimshelActiveFrameV1};
use smithay::reexports::wayland_server::{Client, DataInit, Dispatch, GlobalDispatch, New};

#[derive(Default)]
pub(super) struct Frames {
    listeners: Vec<MimshelActiveFrameV1>,
    last: Option<Rect>,
}

impl Frames {
    pub(super) fn new(dh: &DisplayHandle) -> Self {
        dh.create_global::<State, MimshelActiveFrameV1, _>(1, ());
        Self::default()
    }
}

fn send(resource: &MimshelActiveFrameV1, frame: Option<Rect>) {
    if let Some(r) = frame {
        resource.geometry(r.x, r.y, r.width as u32, r.height as u32);
    } else {
        resource.geometry(0, 0, 0, 0);
    }
}

impl State {
    fn active_frame(&self) -> Option<Rect> {
        if self.protocols.locked {
            return None;
        }
        let id = self.model.focus?;
        let mut r = self.model.rect(id)?;
        r.height = r.height.saturating_add(self.model.title_height(id));
        Some(r)
    }

    pub(super) fn publish_active_frame(&mut self) {
        self.protocols.frames.listeners.retain(Resource::is_alive);
        if self.protocols.frames.listeners.is_empty() {
            return;
        }
        let frame = self.active_frame();
        let frames = &mut self.protocols.frames;
        if frames.last != frame {
            frames.last = frame;
            for resource in &frames.listeners {
                send(resource, frame);
            }
        }
    }
}

impl GlobalDispatch<MimshelActiveFrameV1, ()> for State {
    fn can_view(client: Client, _: &()) -> bool {
        crate::state::privileged(&client)
    }
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<MimshelActiveFrameV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        let resource = init.init(resource, ());
        let frame = state.active_frame();
        if state.protocols.frames.listeners.is_empty() {
            state.protocols.frames.last = frame;
        }
        send(&resource, frame);
        state.protocols.frames.listeners.push(resource);
    }
}

impl Dispatch<MimshelActiveFrameV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &MimshelActiveFrameV1,
        _: mimshel_active_frame_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}
