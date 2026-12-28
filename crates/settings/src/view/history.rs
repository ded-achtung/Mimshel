use super::*;

/// A conditional edit. The worker checks these expectations under the
/// configuration lock, also for every entry in a reset.
#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub key: String,
    pub expected: String,
    pub value: String,
}

pub fn reversible(key: &str) -> bool {
    matches!(
        key,
        "dock.icon_size"
            | "dock.zoom"
            | "dock.hide"
            | "look.accent"
            | "look.density"
            | "look.appearance"
            | "look.motion"
            | "look.language"
            | "terminal.osc52"
            | "look.wallpaper_fps"
            | "look.wallpaper_resolution"
            | "look.wallpaper_decoder"
            | "look.wallpaper_smooth"
            | "look.wallpaper_battery"
            | "look.pause_video"
    ) || key.starts_with("trackpad.")
}

#[derive(Default)]
pub(super) struct History {
    pub(super) pins: Vec<String>,
    pub(super) undo: Vec<Change>,
    pub(super) preview: Vec<Change>,
}

impl SettingsView {
    pub fn set_pins(&mut self, keys: Vec<String>) {
        self.history.pins = keys;
        self.reveal_side = true;
        self.version += 1;
    }

    pub(super) fn pin(&mut self, i: usize) -> Action {
        let Some(key) = self.rows().get(i).map(|r| r.key.clone()) else {
            return Action::Nothing;
        };
        if !mimshel_core::config::SETTINGS
            .iter()
            .any(|(k, _)| *k == key)
        {
            return Action::Nothing;
        }
        let mut keys = self.history.pins.clone();
        if keys.contains(&key) {
            keys.retain(|k| k != &key)
        } else {
            keys.insert(0, key);
            keys.truncate(6);
        }
        let text = keys.join("\n");
        self.set_pins(keys);
        Action::Set("local.favorites".into(), text)
    }

    pub(super) fn favorite_rows(&self) -> Vec<(usize, usize, String)> {
        self.history
            .pins
            .iter()
            .filter_map(|key| {
                self.pages.iter().enumerate().find_map(|(page, p)| {
                    let rows = Self::page_rows(Some(p));
                    rows.iter()
                        .enumerate()
                        .find(|(_, r)| &r.key == key)
                        .map(|(i, r)| (page, i, r.label.clone()))
                })
            })
            .collect()
    }

    pub(super) fn open_setting(&mut self, id: &str, key: &str) -> Action {
        let Some(p) = self.pages.iter().position(|p| p.id == id) else {
            return Action::Nothing;
        };
        if let Some(i) = Self::page_rows(self.pages.get(p))
            .iter()
            .position(|r| r.key == key)
        {
            self.favorite(p, i)
        } else {
            self.reset_query();
            self.select(p);
            Action::Redraw
        }
    }

    pub(super) fn favorite(&mut self, page: usize, row: usize) -> Action {
        self.reset_query();
        self.select(page);
        if self.page_id() == "wallpaper" {
            self.video_options = Some(true)
        }
        self.focus = Some(row);
        self.jump_to = Some(row);
        if self.page_id() == "trackpad"
            && let PageKind::Rows(groups) = &self.pages[page].kind
        {
            let mut end = 0;
            if let Some(tab) = groups.iter().position(|g| {
                end += g.rows.len();
                row < end
            }) {
                self.pad.select(tab);
                self.preview_row(row, false);
            }
        }
        Action::Redraw
    }

    pub fn offer_undo(&mut self, changes: Vec<Change>) {
        self.history.undo = changes;
        self.version += 1;
    }

    pub(super) fn undo(&mut self) -> Action {
        if self.history.undo.is_empty() {
            return Action::Nothing;
        }
        self.version += 1;
        Action::Conditional(std::mem::take(&mut self.history.undo))
    }

    pub(super) fn defaults(&mut self) -> Action {
        let defaults = crate::model::values(&mimshel_core::config::Config::default());
        let mut changes: Vec<Change> = Vec::new();
        for row in self.rows() {
            if !reversible(&row.key) || changes.iter().any(|c| c.key == row.key) {
                continue;
            }
            let Some(value) = defaults.get(&row.key) else {
                continue;
            };
            if self.value(&row.key) != value {
                changes.push(Change {
                    key: row.key.clone(),
                    expected: self.value(&row.key).into(),
                    value: value.clone(),
                });
            }
        }
        if changes.is_empty() {
            self.set_status(Some(t(self.lang, "settings.at_defaults").to_owned()));
            self.applied_ticks = 3;
            return Action::Redraw;
        }
        self.history.preview = changes;
        self.version += 1;
        Action::Redraw
    }

    pub(super) fn confirm_defaults(&mut self, yes: bool) -> Action {
        self.version += 1;
        let changes = std::mem::take(&mut self.history.preview);
        if yes {
            Action::Conditional(changes)
        } else {
            Action::Redraw
        }
    }

    pub(super) fn draw_defaults(&mut self, pm: &mut Canvas, fonts: &mut Fonts) {
        let (w, h) = (pm.width() as f32, pm.height() as f32);
        fill(pm, (0., 0., w, h), [0, 0, 0, 140], 0.);
        let width = (w - 32.).min(500.);
        let height = 110. + self.history.preview.len() as f32 * 24.;
        let (x, y) = ((w - width) * 0.5, (h - height) * 0.5);
        fill(pm, (x, y, width, height), theme().toolbar(), 12.);
        let title = t(self.lang, "settings.defaults");
        self.texts.draw(
            fonts,
            pm,
            title,
            &text_sel_style(),
            x + 16.,
            y + 14.,
            Some(width - 32.),
        );
        for (i, c) in self.history.preview.iter().enumerate() {
            let label = self
                .rows()
                .iter()
                .find(|r| r.key == c.key)
                .map(|r| r.label.clone())
                .unwrap_or_default();
            let text = format!("{}   {} → {}", label, c.expected, c.value);
            self.texts.draw(
                fonts,
                pm,
                &text,
                &value_style(),
                x + 16.,
                y + 44. + i as f32 * 24.,
                Some(width - 32.),
            );
        }
        self.button(
            pm,
            fonts,
            (x + width - 180., y + height - 46., 164., 30.),
            title,
            Hit::ResetYes,
            true,
        );
        self.button(
            pm,
            fonts,
            (x + 16., y + height - 46., 100., 30.),
            t(self.lang, "keys.cancel"),
            Hit::ResetNo,
            false,
        );
    }
}
