//! Gesture bindings and recognition, independent of the display protocol.
//! Finish on finger lift: cancellation and direction changes are still possible
//! after crossing a threshold. A gesture can dispatch at most one action.
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Gesture {
    Up,
    Down,
    Left,
    Right,
    FourUp,
    FourDown,
    FourLeft,
    FourRight,
    Pinch,
    Spread,
}

impl Gesture {
    pub const ALL: [Self; 10] = [
        Self::Up,
        Self::Down,
        Self::Left,
        Self::Right,
        Self::FourUp,
        Self::FourDown,
        Self::FourLeft,
        Self::FourRight,
        Self::Pinch,
        Self::Spread,
    ];

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|g| g.key() == key || g.short() == key)
    }

    pub fn short(self) -> &'static str {
        &self.key()["trackpad.".len()..]
    }

    pub fn fingers(self) -> u32 {
        match self {
            Self::Pinch | Self::Spread => 2,
            Self::Up | Self::Down | Self::Left | Self::Right => 3,
            Self::FourUp | Self::FourDown | Self::FourLeft | Self::FourRight => 4,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Up => "trackpad.three_up",
            Self::Down => "trackpad.three_down",
            Self::Left => "trackpad.three_left",
            Self::Right => "trackpad.three_right",
            Self::FourUp => "trackpad.four_up",
            Self::FourDown => "trackpad.four_down",
            Self::FourLeft => "trackpad.four_left",
            Self::FourRight => "trackpad.four_right",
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
    pub pinch_sensitivity: u32,
    pub rules: Rules,
    pub bindings: [Action; Gesture::ALL.len()],
}

impl Default for Trackpad {
    fn default() -> Self {
        use Action::*;
        Self {
            enabled: true,
            sensitivity: 50,
            pinch_sensitivity: 50,
            rules: Rules::default(),
            bindings: Gesture::ALL.map(|g| match g {
                Gesture::Up => Overview,
                Gesture::Down => Desktop,
                Gesture::Left => Previous,
                Gesture::Right => Next,
                Gesture::FourUp => Apps,
                Gesture::FourDown | Gesture::FourLeft | Gesture::FourRight => Off,
                Gesture::Pinch => ZoomOut,
                Gesture::Spread => ZoomIn,
            }),
        }
    }
}

/// Only swipes are overridden. A pinch always follows the global native zoom policy.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Rules(BTreeMap<(String, Gesture), Action>);

pub fn app_key(class: &str) -> Option<String> {
    let class = class.trim();
    (!class.is_empty()
        && class.len() <= 256
        && !class
            .chars()
            .any(|c| c.is_control() || matches!(c, ',' | ':')))
    .then(|| class.to_ascii_lowercase())
}

impl Rules {
    pub fn parse<'a>(list: impl IntoIterator<Item = &'a str>) -> Option<Self> {
        let mut rules = Self::default();
        for entry in list {
            let (app, rest) = entry.split_once(':')?;
            let (key, value) = rest.split_once(':')?;
            let gesture = Gesture::from_key(key)?;
            if gesture.fingers() == 2
                || rules
                    .0
                    .insert((app_key(app)?, gesture), Action::parse(value)?)
                    .is_some()
            {
                return None;
            }
        }
        Some(rules)
    }

    pub fn strings(&self) -> Vec<String> {
        self.0
            .iter()
            .map(|((app, g), a)| format!("{app}:{}:{}", g.short(), a.name()))
            .collect()
    }

    pub fn apps(&self) -> impl Iterator<Item = &str> {
        self.0.keys().map(|(app, _)| app.as_str())
    }

    pub fn get(&self, app: &str, g: Gesture) -> Option<Action> {
        self.0.get(&(app_key(app)?, g)).copied()
    }

    pub fn update(&mut self, app: &str, g: Gesture, value: &str) -> Option<()> {
        if g.fingers() == 2 {
            return None;
        }
        let key = (app_key(app)?, g);
        if value == "inherit" {
            self.0.remove(&key);
        } else {
            self.0.insert(key, Action::parse(value)?);
        }
        Some(())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Trackpad {
    pub fn action_for(&self, gesture: Gesture, class: Option<&str>) -> Action {
        class
            .and_then(|app| self.rules.get(app, gesture))
            .unwrap_or_else(|| self.binding(gesture))
    }

    pub fn binding(&self, gesture: Gesture) -> Action {
        self.bindings[gesture as usize]
    }
    pub fn swipes(&self) -> bool {
        self.enabled
            && (self.rules.0.values().any(|a| *a != Action::Off)
                || Gesture::ALL
                    .into_iter()
                    .any(|g| g.fingers() > 2 && self.binding(g) != Action::Off))
    }
    pub fn pinches(&self) -> bool {
        self.enabled
            && Gesture::ALL
                .into_iter()
                .any(|g| g.fingers() == 2 && self.binding(g) != Action::Off)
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
        self.report(device, cancelled, sensitivity, sensitivity)?
            .recognized()
    }

    pub fn report(
        &mut self,
        device: u16,
        cancelled: bool,
        swipe: u32,
        pinch: u32,
    ) -> Option<Sample> {
        if device != self.device || self.fingers == 0 {
            return None;
        }
        let s = std::mem::take(self);
        let (direction, amount, threshold, enough, supported) = if let Some(scale) = s.scale {
            let limit = 1.28 - 0.2 * (pinch.min(100) as f32 / 100.);
            let direction = if scale >= 1. {
                Gesture::Spread
            } else {
                Gesture::Pinch
            };
            let distance = (scale.max(1. / scale) - 1.) * 100.;
            (
                Some(direction),
                distance,
                (limit - 1.) * 100.,
                scale >= limit || scale <= 1. / limit,
                s.fingers == 2,
            )
        } else {
            let amount = s.x.abs().max(s.y.abs());
            let limit = 90. - 64. * (swipe.min(100) as f32 / 100.);
            let direction = if s.y.abs() > s.x.abs() * 1.25 {
                match (s.fingers, s.y < 0.) {
                    (3, true) => Some(Gesture::Up),
                    (3, false) => Some(Gesture::Down),
                    (4, true) => Some(Gesture::FourUp),
                    (4, false) => Some(Gesture::FourDown),
                    _ => None,
                }
            } else if s.x.abs() > s.y.abs() * 1.25 {
                match (s.fingers, s.x < 0.) {
                    (3, true) => Some(Gesture::Left),
                    (3, false) => Some(Gesture::Right),
                    (4, true) => Some(Gesture::FourLeft),
                    (4, false) => Some(Gesture::FourRight),
                    _ => None,
                }
            } else {
                None
            };
            (
                direction,
                amount,
                limit,
                amount >= limit,
                matches!(s.fingers, 3 | 4),
            )
        };
        let outcome = if cancelled {
            Outcome::Cancelled
        } else if !supported {
            Outcome::Unsupported
        } else if !enough {
            Outcome::Short
        } else if direction.is_none() {
            Outcome::Diagonal
        } else {
            Outcome::Detected
        };
        Some(Sample {
            fingers: s.fingers,
            direction,
            amount: amount.round() as u32,
            threshold: threshold.round() as u32,
            outcome,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Detected,
    Short,
    Diagonal,
    Cancelled,
    Unsupported,
}

/// The last completed stroke, without pointer positions or a movement history.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    pub fingers: u32,
    pub direction: Option<Gesture>,
    pub amount: u32,
    pub threshold: u32,
    pub outcome: Outcome,
}

impl Sample {
    pub fn recognized(self) -> Option<Gesture> {
        self.direction.filter(|_| self.outcome == Outcome::Detected)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn independent_thresholds_and_rejections() {
        let mut s = Stroke::default();
        for (swipe, pinch) in [(0, 100), (100, 0)] {
            s.begin(7, 3, false);
            s.swipe(7, 56., 0.);
            let r = s.report(7, false, swipe, pinch).unwrap();
            assert_eq!(r.recognized().is_some(), swipe == 100);
            s.begin(7, 2, true);
            s.pinch(7, 1.15);
            assert_eq!(
                s.report(7, false, swipe, pinch)
                    .unwrap()
                    .recognized()
                    .is_some(),
                pinch == 100
            );
        }
        for (n, x, y, cancel, want) in [
            (3, 95., -90., false, Outcome::Diagonal),
            (4, 12., 1., false, Outcome::Short),
            (2, 90., 0., false, Outcome::Unsupported),
            (4, 100., 0., true, Outcome::Cancelled),
        ] {
            s.begin(9, n, false);
            s.swipe(9, x, y);
            let r = s.report(9, cancel, 50, 50).unwrap();
            assert_eq!(r.outcome, want);
            assert_eq!(r.recognized(), None);
            assert!(s.report(9, false, 50, 50).is_none());
        }
    }

    #[test]
    fn old_profiles_split_thresholds_and_app_rules_round_trip() {
        use crate::config::{Config, set_value, toml_error};
        let text = "[trackpad]\nsensitivity=72\nfour_down='desktop'\n";
        let cfg = Config::from_toml(text);
        assert_eq!(cfg.trackpad.pinch_sensitivity, 72);
        let text = set_value(text, "trackpad", "sensitivity", toml_edit::Value::from(20)).unwrap();
        let mut cfg = Config::from_toml(&text);
        assert_eq!(
            (cfg.trackpad.sensitivity, cfg.trackpad.pinch_sensitivity),
            (20, 72)
        );
        let g = Gesture::FourDown;
        cfg.trackpad.rules.update("Test.App", g, "search").unwrap();
        assert_eq!(cfg.trackpad.action_for(g, Some("TEST.App")), Action::Search);
        assert_eq!(cfg.trackpad.action_for(g, Some("other")), Action::Desktop);
        let text = cfg.to_toml();
        assert_eq!(toml_error(&text), None);
        assert_eq!(Config::from_toml(&text).trackpad, cfg.trackpad);
        cfg.trackpad.rules.update("TEST.APP", g, "inherit").unwrap();
        assert!(cfg.trackpad.rules.is_empty());
        assert_eq!(cfg.trackpad.binding(g), Action::Desktop);
        for bad in [
            "rules=['bad']",
            "rules=['a:pinch:search']",
            "rules=['a:three_up:run']",
            "rules=['a:three_up:off','A:three_up:apps']",
            "pinch_sensitivity=102",
        ] {
            assert!(toml_error(&format!("[trackpad]\n{bad}")).is_some());
        }
    }

    #[test]
    fn only_a_complete_unambiguous_swipe_can_trigger_an_action() {
        let mut s = Stroke::default();
        for (fingers, x, y, expected) in [
            (3, 0., -80., Some(Gesture::Up)),
            (3, 10., 80., Some(Gesture::Down)),
            (4, 0., -80., Some(Gesture::FourUp)),
            (4, 0., 80., Some(Gesture::FourDown)),
            (4, -80., 7., Some(Gesture::FourLeft)),
            (4, 80., -6., Some(Gesture::FourRight)),
            (4, 80., 80., None),
            (4, -20., 0., None),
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
    fn extra_swipes_are_opt_in_and_keep_existing_bindings() {
        use crate::config::Config;
        let prior =
            Config::from_toml("[trackpad]\nfour_up='search'\npinch='previous'\nspread='next'");
        assert_eq!(prior.trackpad.binding(Gesture::FourUp), Action::Search);
        assert_eq!(prior.trackpad.binding(Gesture::Pinch), Action::Previous);
        assert_eq!(prior.trackpad.binding(Gesture::Spread), Action::Next);
        for g in [Gesture::FourDown, Gesture::FourLeft, Gesture::FourRight] {
            assert_eq!(prior.trackpad.binding(g), Action::Off);
            let mut pad = Trackpad::default();
            pad.bindings.fill(Action::Off);
            assert!(!pad.swipes() && !pad.pinches());
            pad.bindings[g as usize] = Action::Search;
            assert!(pad.swipes() && !pad.pinches());
        }
        let config = Config::from_toml(
            "[trackpad]\nfour_down='desktop'\nfour_left='previous'\nfour_right='next'",
        );
        assert_eq!(config.trackpad.binding(Gesture::FourDown), Action::Desktop);
        assert_eq!(config.trackpad.binding(Gesture::FourLeft), Action::Previous);
        assert_eq!(config.trackpad.binding(Gesture::FourRight), Action::Next);
        assert_eq!(
            Config::from_toml(&config.to_toml()).trackpad,
            config.trackpad
        );
        assert!(config.trackpad.native_zoom());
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
            "four_right='run'",
            "three_down=2",
            "enabled='false'",
            "sensitivity=101",
            "spread='invalid'",
        ] {
            assert!(toml_error(&format!("[trackpad]\n{bad}")).is_some());
        }
    }
}
