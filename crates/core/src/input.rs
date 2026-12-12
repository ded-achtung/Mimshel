//! Ввод с клавиатуры, уже переведённый в понятный вид (без привязки к X11).

/// Клавиша после перевода.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Return,
    Escape,
    BackSpace,
    Delete,
    Tab,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
    /// F2 — переименовать (на рабочем столе, как в Windows).
    F2,
    /// Остальные функциональные клавиши: F1, F3–F12 (номер) — нужны терминалу.
    F(u8),
    Insert,
    /// Мультимедийные клавиши громкости (их обрабатывает экран блокировки).
    VolumeUp,
    VolumeDown,
    VolumeMute,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyPress {
    pub key: Key,
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    /// Клавиша Super (с логотипом Windows) — на Mac её место занимает Cmd.
    pub logo: bool,
}

impl KeyPress {
    /// Нажатие без Ctrl, Alt и Shift (для проверок).
    pub fn plain(key: Key) -> KeyPress {
        KeyPress {
            key,
            ctrl: false,
            shift: false,
            alt: false,
            logo: false,
        }
    }
}

const RU: &str = "йцукенгшщзхъфывапролджэячсмитьбюё";
const EN: &str = "qwertyuiop[]asdfghjkl;'zxcvbnm,.\x60";

/// Secondary keycap legend on a Russian keyboard.
pub fn russian_legend(c: char) -> Option<char> {
    EN.chars()
        .position(|k| k == c.to_ascii_lowercase())
        .and_then(|i| RU.chars().nth(i))
}

/// Physical shortcut key, independent of the current US/Russian layout.
pub fn latin(c: char) -> char {
    let c = c.to_lowercase().next().unwrap_or(c);
    RU.chars()
        .position(|r| r == c)
        .and_then(|i| EN.chars().nth(i))
        .unwrap_or(c)
}
