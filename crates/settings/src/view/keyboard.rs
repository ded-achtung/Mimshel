use super::*;

impl SettingsView {
    // Follow the same rows as the painter, including the selected touchpad tab.
    pub(super) fn tab(&mut self, reverse: bool) -> Action {
        if self.page_id() == "wallpaper" {
            self.video_options = Some(true);
        }
        let start = self.editing.as_ref().map(|e| e.0).or(self.focus);
        let eligible: Vec<_> = self
            .rows()
            .iter()
            .enumerate()
            .filter_map(|(i, r)| {
                if matches!(r.control, Control::None) {
                    return None;
                }
                if self.page_id() == "trackpad"
                    && let PageKind::Rows(groups) = &self.pages[self.page].kind
                {
                    let first: usize = groups.iter().take(self.pad.tab).map(|g| g.rows.len()).sum();
                    let last = first + groups.get(self.pad.tab).map_or(0, |g| g.rows.len());
                    if !(first..last).contains(&i) || !self.pad.visible(&r.key) {
                        return None;
                    }
                }
                Some(i)
            })
            .collect();
        if eligible.is_empty() {
            return Action::Nothing;
        }
        let current = start.and_then(|n| eligible.iter().position(|&i| i == n));
        let n = eligible.len();
        let next = if reverse {
            current.map_or(n - 1, |i| (i + n - 1) % n)
        } else {
            current.map_or(0, |i| (i + 1) % n)
        };
        let action = self.commit_to(After::Stay);
        if self.editing.is_none() {
            self.finding = false;
            self.open = None;
            self.focus = Some(eligible[next]);
            self.jump_to = self.focus;
            self.version += 1;
        }
        if action == Action::Nothing {
            Action::Redraw
        } else {
            action
        }
    }

    pub(super) fn number(&mut self, i: usize) -> Action {
        let Some(row) = self.rows().get(i).copied() else {
            return Action::Nothing;
        };
        self.start_edit(i, self.value(&row.key).to_owned());
        self.focus = Some(i);
        Action::Redraw
    }

    pub(super) fn focused_key(&mut self, k: KeyPress) -> Option<Action> {
        if self.open.is_some() || self.finding || self.editing.is_some() || k.ctrl || k.alt {
            return None;
        }
        let i = self.focus?;
        let row = (*self.rows().get(i)?).clone();
        let activate = matches!(k.key, Key::Return | Key::Char(' '));
        let arrow = matches!(k.key, Key::Left | Key::Right);
        if let Control::Choice(opts) = &row.control
            && matches!(
                row.key.as_str(),
                "look.accent" | "look.appearance" | "look.density"
            )
            && (arrow || activate)
            && !opts.is_empty()
        {
            let at = opts
                .iter()
                .position(|o| o.0 == self.value(&row.key))
                .unwrap_or(0);
            let step = if k.key == Key::Left {
                opts.len() - 1
            } else {
                1
            };
            return Some(self.choose(i, (at + step) % opts.len()));
        }
        if k.key == Key::Escape {
            self.focus = None;
            self.reset_query();
            return Some(Action::Redraw);
        }
        if (activate || k.key == Key::F2) && matches!(row.control, Control::Slider { .. }) {
            return Some(self.number(i));
        }
        activate.then(|| self.activate(i, 0.))
    }

    pub(super) fn validate_input(&self, i: usize, key: &str, text: &str) -> Result<(), String> {
        if let Some(row) = self.rows().get(i)
            && let Control::Slider { min, max } = row.control
            && (key.starts_with("device.") || key.starts_with("keyboard."))
        {
            return if text.parse::<u32>().is_ok_and(|v| (min..=max).contains(&v)) {
                Ok(())
            } else {
                Err(format!("{min}–{max}"))
            };
        }
        mimshel_core::config::setting_value(key, text).map(|_| ())
    }
}
