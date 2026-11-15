//! The active keyboard layout, told to the shell (`mimshel_keyboard_v1`,
//! `crates/shell-protocol`): a panel never has the keyboard, so the layout
//! in `wl_keyboard.modifiers` never reaches the shell's indicator.
use super::*;
use mimshel_shell_protocol::server::mimshel_keyboard_v1::{self, MimshelKeyboardV1};
use smithay::{
    input::keyboard::Layout,
    reexports::wayland_server::{Client, DataInit, Dispatch, GlobalDispatch, New},
};

pub(super) struct Layouts {
    listeners: Vec<MimshelKeyboardV1>,
    /// What the listeners were last told: the layouts' codes and the
    /// active one's number.
    told_codes: Option<String>,
    told: Option<u32>,
}
impl Layouts {
    pub(super) fn new(dh: &DisplayHandle) -> Self {
        dh.create_global::<State, MimshelKeyboardV1, _>(1, ());
        Self {
            listeners: Vec::new(),
            told_codes: None,
            told: None,
        }
    }
}

impl State {
    /// The active layout's number and how many layouts the keymap has.
    fn keyboard_layout(&mut self) -> (u32, u32) {
        let keyboard = self.keyboard.clone();
        keyboard.with_xkb_state(self, |context| {
            let xkb = context.xkb().lock().unwrap_or_else(|p| p.into_inner());
            (xkb.active_layout().0, xkb.layouts().count() as u32)
        })
    }

    /// Give the keyboard other layouts (`config.layout` — their codes,
    /// "us,de,ru"). The codes are kept for the shell alongside: the keymap
    /// compiled from them does not say them back.
    pub fn set_keyboard_layouts(
        &mut self,
        config: smithay::input::keyboard::XkbConfig<'_>,
    ) -> Result<(), smithay::input::keyboard::Error> {
        let codes = config.layout.to_string();
        let keyboard = self.keyboard.clone();
        keyboard.set_xkb_config(self, config)?;
        self.keyboard_layouts = codes;
        self.publish_keyboard_layout();
        Ok(())
    }

    /// Tell the shell when the active layout has changed, however it did:
    /// the switching key, a new keymap, the shell's own request.
    pub(crate) fn publish_keyboard_layout(&mut self) {
        self.protocols.layouts.listeners.retain(Resource::is_alive);
        if self.protocols.layouts.listeners.is_empty() {
            return;
        }
        if self.protocols.layouts.told_codes.as_deref() != Some(self.keyboard_layouts.as_str()) {
            self.protocols.layouts.told_codes = Some(self.keyboard_layouts.clone());
            for listener in &self.protocols.layouts.listeners {
                listener.layouts(self.keyboard_layouts.clone());
            }
        }
        let (active, _) = self.keyboard_layout();
        if self.protocols.layouts.told == Some(active) {
            return;
        }
        self.protocols.layouts.told = Some(active);
        for listener in &self.protocols.layouts.listeners {
            listener.group(active);
        }
    }
}

impl GlobalDispatch<MimshelKeyboardV1, ()> for State {
    fn can_view(client: Client, _: &()) -> bool {
        crate::state::privileged(&client)
    }
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<MimshelKeyboardV1>,
        _: &(),
        init: &mut DataInit<'_, Self>,
    ) {
        let listener = init.init(resource, ());
        // A new listener learns it all at once, not at the next change.
        let (active, _) = state.keyboard_layout();
        listener.layouts(state.keyboard_layouts.clone());
        listener.group(active);
        state.protocols.layouts.listeners.push(listener);
    }
}
impl Dispatch<MimshelKeyboardV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &MimshelKeyboardV1,
        request: mimshel_keyboard_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let mimshel_keyboard_v1::Request::SetGroup { group } = request else {
            return;
        };
        let (_, count) = state.keyboard_layout();
        // Not while locked: the lock screen's keyboard is not the shell's
        // to change. A number the keymap does not have is ignored.
        if state.protocols.locked || group >= count {
            return;
        }
        let keyboard = state.keyboard.clone();
        keyboard.with_xkb_state(state, |mut context| context.set_layout(Layout(group)));
        state.publish_keyboard_layout();
    }
}
