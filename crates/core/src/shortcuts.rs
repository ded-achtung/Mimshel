//! Keyboard shortcuts shared by Settings, the launchers and Xfce setup.
//! Preserve the original spelling on a binding: it is part of an Xfce path.
use crate::input::{Key, KeyPress, latin};

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct Chord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub logo: bool,
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub window: bool,
    pub keys: String,
    pub action: String,
    pub notify: Option<bool>,
}

impl Binding {
    pub fn chord(&self) -> Option<Chord> {
        Chord::parse(&self.keys)
    }
}

pub const PUNCTUATION: &[(&str, char, char)] = &[
    ("grave", '\x60', '~'),
    ("minus", '-', '_'),
    ("equal", '=', '+'),
    ("bracketleft", '[', '{'),
    ("bracketright", ']', '}'),
    ("backslash", '\\', '|'),
    ("semicolon", ';', ':'),
    ("apostrophe", '\'', '"'),
    ("comma", ',', '<'),
    ("period", '.', '>'),
    ("slash", '/', '?'),
];

fn canonical_key(s: &str) -> String {
    match s {
        "Prior" => "Page_Up".into(),
        "Next" => "Page_Down".into(),
        "ISO_Left_Tab" => "Tab".into(),
        "KP_Insert" => "KP_0".into(),
        "KP_End" => "KP_1".into(),
        "KP_Down" => "KP_2".into(),
        "KP_Page_Down" | "KP_Next" => "KP_3".into(),
        "KP_Left" => "KP_4".into(),
        "KP_Begin" => "KP_5".into(),
        "KP_Right" => "KP_6".into(),
        "KP_Home" => "KP_7".into(),
        "KP_Up" => "KP_8".into(),
        "KP_Page_Up" | "KP_Prior" => "KP_9".into(),
        "KP_Delete" => "KP_Decimal".into(),
        s if s.len() == 1 => s.to_ascii_lowercase(),
        s => s.to_string(),
    }
}

impl Chord {
    pub fn parse(mut text: &str) -> Option<Self> {
        let mut chord = Self::default();
        while let Some(rest) = text.strip_prefix('<') {
            let (modifier, tail) = rest.split_once('>')?;
            let flag = match modifier.to_ascii_lowercase().as_str() {
                "primary" | "ctrl" | "control" => &mut chord.ctrl,
                "shift" => &mut chord.shift,
                "alt" | "mod1" => &mut chord.alt,
                "super" | "mod4" => &mut chord.logo,
                _ => return None,
            };
            *flag = true;
            text = tail;
        }
        if text.is_empty()
            || text.len() > 64
            || !text.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        {
            return None;
        }
        chord.key = canonical_key(text);
        Some(chord)
    }

    pub fn accelerator(&self) -> String {
        let mut s = String::new();
        for (on, tag) in [
            (self.ctrl, "<Primary>"),
            (self.shift, "<Shift>"),
            (self.alt, "<Alt>"),
            (self.logo, "<Super>"),
        ] {
            if on {
                s.push_str(tag);
            }
        }
        s.push_str(&self.key);
        s
    }

    pub fn modifiers(&self) -> impl Iterator<Item = &'static str> {
        [
            (self.ctrl, "Ctrl"),
            (self.alt, "Alt"),
            (self.shift, "Shift"),
            (self.logo, "Super"),
        ]
        .into_iter()
        .filter_map(|(on, label)| on.then_some(label))
    }

    /// Avoid taking regular typing or navigation away from all applications.
    pub fn assignable(&self) -> bool {
        let key = self.key.as_str();
        let special = matches!(
            key,
            "Print"
                | "Pause"
                | "XF86AudioRaiseVolume"
                | "XF86AudioLowerVolume"
                | "XF86AudioMute"
                | "XF86AudioPlay"
                | "XF86AudioNext"
                | "XF86AudioPrev"
                | "XF86MonBrightnessDown"
                | "XF86MonBrightnessUp"
                | "XF86Display"
                | "XF86Mail"
                | "XF86WWW"
                | "HomePage"
        ) || key
            .strip_prefix('F')
            .is_some_and(|s| s.parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)));
        let ordinary = (key.len() == 1 && key.as_bytes()[0].is_ascii_alphanumeric())
            || PUNCTUATION.iter().any(|(name, _, _)| *name == key)
            || matches!(
                key,
                "space"
                    | "Return"
                    | "Tab"
                    | "Escape"
                    | "BackSpace"
                    | "Delete"
                    | "Insert"
                    | "Left"
                    | "Right"
                    | "Up"
                    | "Down"
                    | "Home"
                    | "End"
                    | "Page_Up"
                    | "Page_Down"
                    | "KP_Add"
                    | "KP_Subtract"
                    | "KP_Divide"
                    | "KP_Multiply"
                    | "KP_Decimal"
                    | "KP_Enter"
            )
            || key
                .strip_prefix("KP_")
                .is_some_and(|k| k.len() == 1 && k.as_bytes()[0].is_ascii_digit());
        special || (ordinary && (self.ctrl || self.alt || self.logo))
    }

    /// A press in an already-open launcher, including the Russian layout.
    pub fn from_press(p: KeyPress) -> Option<Self> {
        let key = match p.key {
            Key::Char(' ') => "space",
            Key::Char(c) => {
                let c = latin(c);
                if c.is_ascii_alphanumeric() {
                    return Some(Self::with_key(p, c.to_string()));
                }
                if let Some(i) = ")!@#$%^&*(".chars().position(|ch| ch == c) {
                    return Some(Self::with_key(p, i.to_string()));
                }
                PUNCTUATION.iter().find(|(_, a, b)| *a == c || *b == c)?.0
            }
            Key::Return => "Return",
            Key::Escape => "Escape",
            Key::Tab => "Tab",
            Key::BackSpace => "BackSpace",
            Key::Delete => "Delete",
            Key::Insert => "Insert",
            Key::Left => "Left",
            Key::Right => "Right",
            Key::Up => "Up",
            Key::Down => "Down",
            Key::PageUp => "Page_Up",
            Key::PageDown => "Page_Down",
            Key::Home => "Home",
            Key::End => "End",
            Key::VolumeMute => "XF86AudioMute",
            Key::VolumeUp => "XF86AudioRaiseVolume",
            Key::VolumeDown => "XF86AudioLowerVolume",
            Key::F2 => "F2",
            Key::F(i) => return Some(Self::with_key(p, format!("F{i}"))),
            Key::Other => return None,
        };
        Some(Self::with_key(p, key.to_string()))
    }

    pub fn with_key(p: KeyPress, key: String) -> Self {
        Self {
            key: canonical_key(&key),
            ctrl: p.ctrl,
            alt: p.alt,
            shift: p.shift,
            logo: p.logo,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn aliases_are_the_same_key() {
        for (a, b) in [
            ("<Ctrl><alt>T", "<alt><Primary>t"),
            ("<Mod4>Prior", "<Super>Page_Up"),
            ("<Super>KP_Next", "<Super>KP_3"),
        ] {
            assert_eq!(Chord::parse(a), Chord::parse(b));
        }
        for a in ["<Super>", "<Super>../x", "<foo>q", "<Alt>q/startup-notify"] {
            assert!(Chord::parse(a).is_none());
        }
        for a in ["a", "<Shift>c", "space", "Return", "<Super>Super_L"] {
            assert!(!Chord::parse(a).unwrap().assignable());
        }
        let p = KeyPress {
            ctrl: true,
            shift: true,
            ..KeyPress::plain(Key::Char('Е'))
        };
        assert_eq!(
            Chord::from_press(p).unwrap().accelerator(),
            "<Primary><Shift>t"
        );
    }
}
