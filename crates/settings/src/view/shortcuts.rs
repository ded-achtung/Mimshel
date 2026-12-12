//! The keyboard preview and the list share one selection. While editing,
//! only the draft changes. The worker receives a binding on explicit Save.
mod labels;
mod layout;
#[cfg(test)]
mod tests;
use super::*;
use mimshel_core::shortcuts::{Binding, Chord};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Target {
    Key(&'static str),
    Select(usize),
    Category(usize),
    Extra,
    Record,
    Cancel,
    Save,
    Refresh,
}

#[derive(Default)]
pub(super) struct Editor {
    bindings: Vec<Binding>,
    selected: usize,
    category: usize,
    extra: bool,
    draft: Option<Chord>,
    capture_left: u8,
    busy: bool,
    loaded: bool,
    problem: Option<&'static str>,
    pub(super) reveal: bool,
}

fn extended(key: &str) -> bool {
    key.starts_with("KP_")
        || key.starts_with("XF86")
        || matches!(key, "HomePage" | "Pause" | "Insert")
}

impl Editor {
    fn choose(&mut self, i: usize) {
        self.selected = i;
        self.extra = self.current().is_some_and(|c| extended(&c.key));
        self.cancel();
        self.reveal = true;
    }
    fn cancel(&mut self) {
        self.draft = None;
        self.capture_left = 0;
        self.problem = None;
    }
    fn current(&self) -> Option<Chord> {
        self.bindings.get(self.selected).and_then(Binding::chord)
    }
    fn conflict(&self, c: &Chord) -> Option<&Binding> {
        self.bindings
            .iter()
            .enumerate()
            .find(|(i, b)| *i != self.selected && b.chord().as_ref() == Some(c))
            .map(|(_, b)| b)
    }
    fn can_save(&self) -> bool {
        self.draft.as_ref().is_some_and(|c| {
            c.assignable() && Some(c) != self.current().as_ref() && self.conflict(c).is_none()
        })
    }
    fn indices(&self, lang: Language, query: &str) -> Vec<usize> {
        let mut matches = Vec::new();
        let mut category = Vec::new();
        let q = query.to_lowercase().replace(' ', "");
        for (i, b) in self.bindings.iter().enumerate() {
            if self.category != 0 && labels::category(b) != self.category {
                continue;
            }
            category.push(i);
            if !q.is_empty() && matches_query(lang, b, &q) {
                matches.push(i);
            }
        }
        if matches.is_empty() {
            category
        } else {
            matches
        }
    }
    pub(super) fn matches(&self, lang: Language, q: &str) -> bool {
        let q = q.replace(' ', "");
        self.bindings.iter().any(|b| matches_query(lang, b, &q))
    }
    pub(super) fn tick(&mut self) -> bool {
        if self.capture_left == 0 {
            return false;
        }
        self.capture_left -= 1;
        if self.capture_left == 0 {
            self.cancel();
            return true;
        }
        false
    }
    pub(super) fn reset(&mut self) {
        self.cancel();
        self.category = 0;
        self.reveal = true;
    }
}

fn matches_query(lang: Language, b: &Binding, q: &str) -> bool {
    labels::label(lang, b)
        .to_lowercase()
        .replace(' ', "")
        .contains(q)
        || b.chord().is_some_and(|c| {
            labels::display(lang, &c)
                .to_lowercase()
                .replace(' ', "")
                .contains(q)
        })
}

impl SettingsView {
    pub fn set_shortcuts(
        &mut self,
        result: Result<Vec<Binding>, &'static str>,
        saved: Option<&Binding>,
    ) {
        self.version += 1;
        let editor = &mut self.shortcuts;
        editor.busy = false;
        editor.loaded = true;
        editor.cancel();
        match result {
            Ok(mut bindings) => {
                let previous = saved.or_else(|| editor.bindings.get(editor.selected));
                // Xfwm's plain arrows and Escape act inside its own move/resize
                // mode. They are not global shortcuts.
                bindings.retain(|b| {
                    !(b.window
                        && matches!(
                            b.action.as_str(),
                            "up_key" | "down_key" | "left_key" | "right_key" | "cancel_key"
                        ))
                });
                bindings.sort_by_key(labels::priority);
                let selected = previous
                    .and_then(|selected| bindings.iter().position(|b| b == selected))
                    .unwrap_or(0);
                editor.bindings = bindings;
                editor.choose(selected);
                if saved.is_some() {
                    self.applied();
                }
            }
            Err(problem) => editor.problem = Some(problem),
        }
    }

    pub fn shortcut_problem(&mut self, error: &'static str) {
        self.set_status(None);
        self.shortcuts.busy = false;
        self.shortcuts.problem = Some(error);
    }

    pub fn saving_shortcut(&self) -> bool {
        self.shortcuts.busy
    }

    pub fn recording_shortcut(&self) -> bool {
        self.shortcuts.capture_left > 0
    }

    pub fn stop_recording(&mut self, failed: bool) {
        if self.recording_shortcut() {
            self.shortcuts.cancel();
            if failed {
                self.shortcuts.problem = Some("keys.mouse");
            }
            self.version += 1;
        }
    }

    /// The display backend only delivers these presses while this window is
    /// focused and the user has asked to record one shortcut.
    pub fn record_key(&mut self, mut press: KeyPress, symbol: &str) -> Action {
        if !self.recording_shortcut() {
            return Action::Nothing;
        }
        let name = symbol.strip_prefix("XK_").unwrap_or(symbol);
        let modifier = match name {
            "Control_L" | "Control_R" => {
                press.ctrl = true;
                true
            }
            "Shift_L" | "Shift_R" => {
                press.shift = true;
                true
            }
            "Super_L" | "Super_R" => {
                press.logo = true;
                true
            }
            "Alt_L" | "Alt_R" | "Meta_L" | "Meta_R" => {
                press.alt = true;
                true
            }
            _ => false,
        };
        let key = if modifier {
            String::new()
        } else if let Some(media) = name.strip_prefix("XF86XK_") {
            format!("XF86{media}")
        } else {
            name.to_string()
        };
        let chord = Chord::with_key(press, key);
        self.version += 1;
        if chord.key == "Escape" && chord.modifiers().next().is_none() {
            self.shortcuts.cancel();
        } else {
            if !modifier {
                self.shortcuts.capture_left = 0;
                self.shortcuts.extra = extended(&chord.key);
            }
            self.shortcuts.draft = Some(chord);
        }
        Action::Redraw
    }

    pub(super) fn shortcut_click(&mut self, t: Target) -> Action {
        use Target::*;
        if self.shortcuts.busy || self.page_id() != "shortcuts" {
            return Action::Nothing;
        }
        self.version += 1;
        let editor = &mut self.shortcuts;
        editor.problem = None;
        match t {
            Refresh => return Action::ReadShortcuts,
            Select(i) if i < editor.bindings.len() => editor.choose(i),
            Category(i) => {
                if i != 0 && !editor.bindings.iter().any(|b| labels::category(b) == i) {
                    return Action::Redraw;
                }
                editor.category = i;
                self.scroll = 0.;
                if let Some(&first) = editor.indices(self.lang, self.query.text()).first() {
                    editor.choose(first);
                } else {
                    editor.cancel();
                }
            }
            Extra => editor.extra = !editor.extra,
            Record if editor.current().is_some() => {
                editor.capture_left = 15;
                editor.draft = Some(Chord::default());
            }
            Key(key) => {
                editor.capture_left = 0;
                let Some(mut chord) = editor.draft.clone().or_else(|| editor.current()) else {
                    return Action::Nothing;
                };
                match key {
                    "Ctrl" => chord.ctrl = !chord.ctrl,
                    "Alt" => chord.alt = !chord.alt,
                    "Shift" => chord.shift = !chord.shift,
                    "Super" => chord.logo = !chord.logo,
                    _ => chord.key = key.into(),
                }
                editor.draft = Some(chord);
            }
            Cancel => editor.cancel(),
            Save if editor.can_save() => {
                let old = editor.bindings[editor.selected].clone();
                let next = editor.draft.take().expect("checked above");
                editor.busy = true;
                editor.capture_left = 0;
                self.set_status(Some(
                    mimshel_core::i18n::t(self.lang, "settings.applying").to_owned(),
                ));
                return Action::Rebind(old, next);
            }
            _ => {}
        }
        Action::Redraw
    }

    pub(super) fn shortcut_key(&mut self, k: KeyPress) -> Option<Action> {
        if self.page_id() != "shortcuts" || self.finding {
            return None;
        }
        if self.shortcuts.draft.is_some() {
            return Some(match k.key {
                Key::Escape => self.shortcut_click(Target::Cancel),
                Key::Return if !k.ctrl && !k.alt && !k.logo && !k.shift => {
                    self.shortcut_click(Target::Save)
                }
                _ => Action::Nothing,
            });
        }
        let indices = self.shortcuts.indices(self.lang, self.query.text());
        let index = indices
            .iter()
            .position(|i| *i == self.shortcuts.selected)
            .unwrap_or(0);
        let target = match k.key {
            Key::Up if index > 0 => Target::Select(indices[index - 1]),
            Key::Down if index + 1 < indices.len() => Target::Select(indices[index + 1]),
            Key::Up | Key::Down => return Some(Action::Nothing),
            Key::Return => Target::Record,
            Key::Tab => {
                Target::Category((self.shortcuts.category + if k.shift { 3 } else { 1 }) % 4)
            }
            _ => return None,
        };
        Some(self.shortcut_click(target))
    }
}
