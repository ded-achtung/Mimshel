//! A field has its own draft. Only a successful write completes a requested
//! navigation or a "Save and close".
use super::*;

#[derive(Default)]
pub(super) struct Draft {
    original: String,
    pub(super) closing: bool,
    destination: Option<usize>,
    pub(super) error: Option<String>,
    saving: std::collections::VecDeque<Submission>,
    pub(super) paste: Option<u64>,
    serial: u64,
}

struct Submission {
    page: &'static str,
    key: String,
    text: String,
    original: String,
    next: After,
}

#[derive(Clone, Copy)]
pub(super) enum After {
    Stay,
    Page(usize),
    Close,
}

impl SettingsView {
    pub(super) fn start_edit(&mut self, i: usize, text: String) {
        self.editing = Some((i, TextField::with_text(&text, text.chars().count())));
        self.draft.original = text;
        self.draft.error = None;
        self.draft.paste = None;
        self.version += 1;
    }

    pub(super) fn sync_field(&mut self) {
        let Some((i, field)) = &self.editing else {
            return;
        };
        let Some(row) = self.rows().get(*i).copied() else {
            return;
        };
        let new = self.value(&row.key);
        if new != self.draft.original {
            if field.text() == self.draft.original || field.text() == new {
                self.start_edit(*i, new.to_owned());
            } else {
                self.draft.error = Some(t(self.lang, "settings.conflict").into());
            }
        }
    }

    pub(super) fn cancel_edit(&mut self) -> Action {
        self.editing = None;
        self.draft.error = None;
        self.draft.paste = None;
        self.version += 1;
        Action::Redraw
    }

    pub fn request_page(&mut self, id: &str) -> Action {
        let Some(i) = self.pages.iter().position(|p| p.id == id) else {
            self.set_status(Some(format!(
                "{} — {}",
                t(self.lang, "settings.unknown_page"),
                id
            )));
            return Action::Redraw;
        };
        if self.page == i
            || self.confirm.is_some()
            || self.saving_shortcut()
            || !self.history.preview.is_empty()
        {
            return Action::Nothing;
        }
        if self.request_close() != Action::Close {
            self.draft.destination = Some(i);
            return Action::Redraw;
        }
        self.reset_query();
        self.select(i);
        Action::Redraw
    }

    pub fn request_close(&mut self) -> Action {
        self.draft.destination = None;
        if self
            .editing
            .as_ref()
            .is_some_and(|(_, f)| f.text() != self.draft.original)
        {
            self.draft.closing = true;
            self.draft.paste = None;
            self.version += 1;
            return Action::Redraw;
        }
        Action::Close
    }

    pub(super) fn close_choice(&mut self, hit: Hit) -> Action {
        self.draft.closing = false;
        self.version += 1;
        let next = self
            .draft
            .destination
            .take()
            .map_or(After::Close, After::Page);
        match hit {
            Hit::SaveEdit => self.commit_to(next),
            Hit::DiscardEdit => {
                self.cancel_edit();
                self.navigate(next)
            }
            _ => Action::Redraw,
        }
    }

    pub(super) fn commit_to(&mut self, next: After) -> Action {
        let Some((i, field)) = &self.editing else {
            return Action::Nothing;
        };
        let Some(key) = self.rows().get(*i).map(|r| r.key.clone()) else {
            return self.cancel_edit();
        };
        let text = field.text().trim().to_string();
        if field.text() == self.draft.original || self.value(&key) == text {
            self.cancel_edit();
            return self.navigate(next);
        }
        if self.value(&key) != self.draft.original && !matches!(next, After::Stay) {
            self.sync_field();
            return Action::Redraw;
        }
        if key == "local.filter" {
            self.cancel_edit();
            self.set(key, text);
            return self.navigate(next);
        }
        if let Err(error) = self.validate_input(*i, &key, &text) {
            self.draft.error = Some(t(self.lang, "settings.failed").replace("{e}", &error));
            self.version += 1;
            return Action::Redraw;
        }
        self.cancel_edit();
        self.draft.saving.push_back(Submission {
            page: self.page_id(),
            key: key.clone(),
            text: text.clone(),
            original: self.draft.original.clone(),
            next,
        });
        self.set(key, text)
    }

    pub(super) fn navigate(&mut self, next: After) -> Action {
        match next {
            After::Stay => Action::Redraw,
            After::Page(i) => self.find_result(i),
            After::Close => Action::Close,
        }
    }

    pub fn field_applied(&mut self, key: &str, result: &Result<(), String>) -> Option<Action> {
        if self.draft.saving.front()?.key != key {
            return None;
        }
        let Submission {
            page,
            text,
            original: previous,
            next,
            ..
        } = self.draft.saving.pop_front()?;
        // Never replace a newer draft or undo a subsequent navigation.
        if self.editing.is_some() || self.page_id() != page || !self.draft.saving.is_empty() {
            return None;
        }
        if let Err(e) = result {
            if let Some(i) = self.rows().iter().position(|r| r.key == key) {
                self.values.insert(key.to_owned(), previous.clone());
                self.start_edit(i, text);
                self.draft.original = previous;
                self.draft.error = Some(t(self.lang, "settings.failed").replace("{e}", e));
            }
            return Some(Action::Redraw);
        }
        Some(self.navigate(next))
    }

    pub(super) fn clipboard_key(&mut self, k: KeyPress) -> Option<Action> {
        let Key::Char(c) = k.key else { return None };
        if !k.ctrl || k.alt || k.logo {
            return None;
        }
        let field = if let Some((_, f)) = &mut self.editing {
            f
        } else if self.finding {
            &mut self.query
        } else {
            return None;
        };
        match mimshel_core::input::latin(c) {
            'a' => {
                field.select_all();
                self.version += 1;
                Some(Action::Redraw)
            }
            'c' if !field.selection().is_empty() => {
                Some(Action::Copy(field.selection().to_owned()))
            }
            'v' => {
                self.draft.serial += 1;
                self.draft.paste = Some(self.draft.serial);
                Some(Action::Paste(self.draft.serial))
            }
            _ => None,
        }
    }

    pub fn pasted(&mut self, id: u64, text: Option<String>) -> Action {
        if self.draft.paste != Some(id) {
            return Action::Nothing;
        }
        self.draft.paste = None;
        let (field, limit) = if let Some((_, f)) = &mut self.editing {
            (f, 4096usize)
        } else if self.finding {
            self.search_cursor = None;
            self.side_scroll = 0.;
            (&mut self.query, 100)
        } else {
            return Action::Nothing;
        };
        let room =
            limit.saturating_sub(field.text().chars().count() - field.selection().chars().count());
        let line: String = text
            .as_deref()
            .unwrap_or("")
            .lines()
            .next()
            .unwrap_or("")
            .chars()
            .filter(|c| !c.is_control())
            .take(room)
            .collect();
        if line.is_empty() {
            return Action::Nothing;
        }
        field.insert(&line);
        self.draft.error = None;
        self.version += 1;
        Action::Redraw
    }

    pub(super) fn draw_close(&mut self, pm: &mut Canvas, fonts: &mut Fonts) {
        let (w, h) = (pm.width() as f32, pm.height() as f32);
        fill(pm, (0., 0., w, h), [0, 0, 0, 140], 0.);
        let width = 410_f32.min(w - 18.);
        let (x, y) = ((w - width) * 0.5, (h - 138.) * 0.5);
        fill(pm, (x, y, width, 138.), theme().toolbar(), 12.);
        self.texts.draw(
            fonts,
            pm,
            t(
                self.lang,
                if self.draft.destination.is_some() {
                    "settings.save_first"
                } else {
                    "settings.unsaved"
                },
            ),
            &text_sel_style(),
            x + 16.,
            y + 18.,
            Some(width - 32.),
        );
        if let Some((i, _)) = &self.editing
            && let Some(row) = self.rows().get(*i)
        {
            let label = row.label.clone();
            self.texts.draw(
                fonts,
                pm,
                &label,
                &value_style(),
                x + 16.,
                y + 46.,
                Some(width - 32.),
            );
        }
        let mut right = x + width - 14.;
        for (key, hit) in [
            ("keys.save", Hit::SaveEdit),
            ("keys.cancel", Hit::CancelEdit),
            ("settings.discard", Hit::DiscardEdit),
        ] {
            let label = t(self.lang, key);
            let bw = self.texts.measure(fonts, label, &text_style()) + 24.;
            right -= bw;
            self.button(
                pm,
                fonts,
                (right, y + 90., bw, 30.),
                label,
                hit,
                hit == Hit::SaveEdit,
            );
            right -= 8.;
        }
    }
}
