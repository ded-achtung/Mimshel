//! The keyboard's layouts for the menu bar's indicator: which there are,
//! which one is active, and switching to another.
//!
//! A Wayland client is told little of this. The keymap has the layouts'
//! descriptions ("English (US)") but not their codes; which one is active
//! comes with `wl_keyboard.modifiers` — only to the window that has the
//! keyboard, and a panel never has it. Our compositor therefore tells the
//! shell both on a channel of its own, `mimshel_keyboard_v1`
//! (`crates/shell-protocol`), and takes the request to switch there too. A
//! program without that channel (our terminal, the settings window) knows
//! the active layout's number while it is being typed in, and nothing else.

use mimshel_platform::{Event, Result};
use mimshel_shell_protocol::client::mimshel_keyboard_v1::{self, MimshelKeyboardV1};
use wayland_client::{Connection, Dispatch, QueueHandle};

use crate::{Display, State, lock};

#[derive(Default)]
pub(crate) struct Layouts {
    /// `None` — the compositor does not offer the channel to us.
    channel: Option<MimshelKeyboardV1>,
    /// The layouts' codes in the keymap's order (`["us", "ru"]`).
    codes: Vec<String>,
    active: u8,
}

impl Layouts {
    pub(crate) fn new(channel: Option<MimshelKeyboardV1>) -> Self {
        Self {
            channel,
            ..Self::default()
        }
    }

    /// The compositor named the layouts ("us,ru"): the event to tell the
    /// parts, if they changed.
    fn set_codes(&mut self, list: &str) -> Option<Event> {
        let codes: Vec<String> = list
            .split(',')
            .map(str::trim)
            .filter(|code| !code.is_empty())
            .map(str::to_string)
            .collect();
        if codes == self.codes {
            return None;
        }
        self.codes = codes;
        Some(Event::KeyboardLayouts)
    }

    fn set_active(&mut self, group: u32) -> Option<Event> {
        let group = u8::try_from(group).unwrap_or(u8::MAX);
        if group == self.active {
            return None;
        }
        self.active = group;
        Some(Event::KeyboardGroup(group))
    }

    /// The layout a window of ours is being typed in
    /// (`wl_keyboard.modifiers`). With the compositor's channel that is the
    /// word to go by, and this one is not needed.
    pub(crate) fn typing_in(&mut self, group: u32) -> Option<Event> {
        if self.channel.is_some() {
            return None;
        }
        self.set_active(group)
    }
}

impl Display {
    /// The layouts' codes in the order of their groups (`["us", "ru"]`).
    pub fn keyboard_layouts(&self) -> Vec<String> {
        lock(&self.state).layouts.codes.clone()
    }

    /// The number of the active layout (from 0).
    pub fn keyboard_group(&self) -> u8 {
        lock(&self.state).layouts.active
    }

    /// Ask the compositor to make layout `group` the active one. Nothing
    /// happens without the shell's channel to it.
    pub fn set_keyboard_group(&self, group: u8) -> Result<()> {
        if let Some(channel) = &lock(&self.state).layouts.channel {
            channel.set_group(u32::from(group));
        }
        self.conn.flush()?;
        Ok(())
    }
}

impl Dispatch<MimshelKeyboardV1, ()> for State {
    fn event(
        state: &mut Self,
        _: &MimshelKeyboardV1,
        event: mimshel_keyboard_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let told = match event {
            mimshel_keyboard_v1::Event::Layouts { codes } => state.layouts.set_codes(&codes),
            mimshel_keyboard_v1::Event::Group { group } => state.layouts.set_active(group),
            _ => None,
        };
        state.events.extend(told);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layouts_are_what_the_compositor_names() {
        let mut layouts = Layouts::default();
        assert_eq!(layouts.set_codes("us,ru"), Some(Event::KeyboardLayouts));
        assert_eq!(layouts.codes, ["us", "ru"]);
        assert_eq!(layouts.set_codes("us, ru,"), None, "the same list again");
        assert_eq!(layouts.set_codes(""), Some(Event::KeyboardLayouts));
        assert!(layouts.codes.is_empty());
    }

    #[test]
    fn without_the_channel_the_layout_follows_the_typing() {
        let mut layouts = Layouts::default();
        assert_eq!(
            layouts.typing_in(0),
            None,
            "the first layout is where it starts"
        );
        assert_eq!(layouts.typing_in(1), Some(Event::KeyboardGroup(1)));
        assert_eq!(layouts.typing_in(1), None);
        assert_eq!(layouts.active, 1);
    }
}
