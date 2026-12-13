//! Gesture bindings and recognition, independent of the display protocol.
//! Finish on finger lift: cancellation and direction changes are still possible
//! after crossing a threshold. A gesture can dispatch at most one action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gesture {
    Up,
    Down,
    Left,
    Right,
    FourUp,
    Pinch,
    Spread,
}

impl Gesture {
    pub const ALL: [Self; 7] = [
        Self::Up,
        Self::Down,
        Self::Left,
        Self::Right,
        Self::FourUp,
        Self::Pinch,
        Self::Spread,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Up => "trackpad.three_up",
            Self::Down => "trackpad.three_down",
            Self::Left => "trackpad.three_left",
            Self::Right => "trackpad.three_right",
            Self::FourUp => "trackpad.four_up",
            Self::Pinch => "trackpad.pinch",
            Self::Spread => "trackpad.spread",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Overview,
    Desktop,
    Previous,
    Next,
    Apps,
    Search,
    ZoomOut,
    ZoomIn,
    Off,
}

impl Action {
    pub const ALL: [Self; 9] = [
        Self::Overview,
        Self::Desktop,
        Self::Previous,
        Self::Next,
        Self::Apps,
        Self::Search,
        Self::ZoomOut,
        Self::ZoomIn,
        Self::Off,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Overview => "overview",
            Self::Desktop => "desktop",
            Self::Previous => "previous",
            Self::Next => "next",
            Self::Apps => "apps",
            Self::Search => "search",
            Self::ZoomOut => "zoom_out",
            Self::ZoomIn => "zoom_in",
            Self::Off => "off",
        }
    }
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.name() == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trackpad {
    pub enabled: bool,
    pub sensitivity: u32,
    pub bindings: [Action; 7],
}

impl Default for Trackpad {
    fn default() -> Self {
        use Action::*;
        Self {
            enabled: true,
            sensitivity: 50,
            bindings: [Overview, Desktop, Previous, Next, Apps, ZoomOut, ZoomIn],
        }
    }
}

impl Trackpad {
    pub fn binding(&self, gesture: Gesture) -> Action {
        self.bindings[gesture as usize]
    }
    pub fn swipes(&self) -> bool {
        self.enabled && self.bindings[..5].iter().any(|a| *a != Action::Off)
    }
    pub fn pinches(&self) -> bool {
        self.enabled && self.bindings[5..].iter().any(|a| *a != Action::Off)
    }
    /// Keep a program's own continuous two-finger zoom unless remapped.
    pub fn native_zoom(&self) -> bool {
        self.binding(Gesture::Pinch) == Action::ZoomOut
            && self.binding(Gesture::Spread) == Action::ZoomIn
    }
}

#[derive(Debug, Default)]
pub struct Stroke {
    device: u16,
    fingers: u32,
    x: f32,
    y: f32,
    scale: Option<f32>,
}

impl Stroke {
    pub fn begin(&mut self, device: u16, fingers: u32, pinch: bool) {
        *self = Self {
            device,
            fingers,
            scale: pinch.then_some(1.),
            ..Self::default()
        };
    }
    pub fn swipe(&mut self, device: u16, dx: f32, dy: f32) {
        if device == self.device && self.scale.is_none() {
            self.x += dx;
            self.y += dy;
        }
    }
    pub fn pinch(&mut self, device: u16, scale: f32) {
        if device == self.device && self.scale.is_some() && scale > 0. {
            self.scale = Some(scale);
        }
    }
    pub fn finish(&mut self, device: u16, cancelled: bool, sensitivity: u32) -> Option<Gesture> {
        if device != self.device {
            return None;
        }
        let s = std::mem::take(self);
        if cancelled {
            return None;
        }
        let speed = sensitivity.min(100) as f32 / 100.;
        if let Some(scale) = s.scale {
            if s.fingers != 2 {
                return None;
            }
            let threshold = 1.28 - 0.2 * speed;
            return if scale >= threshold {
                Some(Gesture::Spread)
            } else if scale <= 1. / threshold {
                Some(Gesture::Pinch)
            } else {
                None
            };
        }
        let distance = 90. - 64. * speed;
        if s.x.abs().max(s.y.abs()) < distance {
            return None;
        }
        if s.y.abs() > s.x.abs() * 1.25 {
            match (s.fingers, s.y < 0.) {
                (3, true) => Some(Gesture::Up),
                (3, false) => Some(Gesture::Down),
                (4, true) => Some(Gesture::FourUp),
                _ => None,
            }
        } else if s.fingers == 3 && s.x.abs() > s.y.abs() * 1.25 {
            Some(if s.x < 0. {
                Gesture::Left
            } else {
                Gesture::Right
            })
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_complete_unambiguous_swipe_can_trigger_an_action() {
        let mut s = Stroke::default();
        for (fingers, x, y, expected) in [
            (3, 0., -80., Some(Gesture::Up)),
            (3, 10., 80., Some(Gesture::Down)),
            (4, 0., -80., Some(Gesture::FourUp)),
            (4, 0., 80., None),
            (3, -80., 0., Some(Gesture::Left)),
            (3, 80., 0., Some(Gesture::Right)),
            (3, 80., 81., None),
            (2, 0., 120., None),
            (5, 123., 0., None),
            (3, 3., 0., None),
        ] {
            s.begin(11, fingers, false);
            s.swipe(11, x / 2., y / 2.);
            s.swipe(12, 300., -120.);
            s.swipe(11, x / 2., y / 2.);
            assert_eq!(s.finish(11, false, 50), expected);
            assert_eq!(s.finish(11, false, 50), None);
        }
        s.begin(11, 3, false);
        s.swipe(11, 120., 0.);
        assert_eq!(s.finish(11, true, 100), None);
        s.begin(11, 3, false);
        s.swipe(11, 34., 0.);
        assert_eq!(s.finish(11, false, 100), Some(Gesture::Right));
    }

    #[test]
    fn zoom_uses_the_cumulative_scale_not_the_sum() {
        let mut s = Stroke::default();
        for (fingers, scale, expected) in [
            (2, 1.3, Some(Gesture::Spread)),
            (2, 0.7, Some(Gesture::Pinch)),
            (2, 1.03, None),
            (3, 1.4, None),
        ] {
            s.begin(11, fingers, true);
            s.pinch(11, 1.15);
            s.pinch(11, scale);
            assert_eq!(s.finish(11, false, 50), expected);
        }
    }

    #[test]
    fn settings_are_validated_and_round_trip() {
        use crate::config::{Config, toml_error};
        let c = Config::from_toml("[trackpad]\nthree_up='search'\nenabled=false\nsensitivity=80\n");
        assert_eq!(c.trackpad.binding(Gesture::Up), Action::Search);
        assert!(!c.trackpad.swipes() && !c.trackpad.pinches());
        assert_eq!(c.trackpad.sensitivity, 80);
        assert_eq!(Config::from_toml(&c.to_toml()).trackpad, c.trackpad);
        for bad in [
            "three_up='run'",
            "three_down=2",
            "enabled='false'",
            "sensitivity=101",
            "spread='invalid'",
        ] {
            assert!(toml_error(&format!("[trackpad]\n{bad}")).is_some());
        }
    }
}
