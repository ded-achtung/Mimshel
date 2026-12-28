//! Live preview in the same order as the selection. Only the visible
//! names are formatted while typing. The worker rechecks every destination.
use super::*;
use mimshel_core::i18n::{Language, t};
use mimshel_desktop::rename_box::RenameResult;
use std::collections::HashSet;

pub struct RenameStep {
    pub source: PathBuf,
    pub identity: FileId,
    pub name: String,
}

struct Row {
    path: PathBuf,
    id: FileId,
    extension: String,
}

pub struct BatchRename {
    rows: Vec<Row>,
    occupied: HashSet<PathBuf>,
    prefix: TextField,
    first: usize,
    language: Language,
}

const PAGE: usize = 6;
impl BatchRename {
    pub fn size(&self) -> (u16, u16) {
        (536, 172 + 30 * self.rows.len().min(PAGE) as u16)
    }

    pub fn click(&self, x: f32, y: f32) -> RenameResult {
        let bottom = f32::from(self.size().1);
        if (bottom - 44.0..bottom - 12.0).contains(&y) {
            if (340.0..520.0).contains(&x) {
                return RenameResult::Commit(self.prefix.text().to_owned());
            }
            if (202.0..332.0).contains(&x) {
                return RenameResult::Cancel;
            }
        }
        RenameResult::Nothing
    }

    pub fn refresh(&mut self, items: &[Item]) {
        self.occupied = items.iter().map(|item| item.path.clone()).collect();
    }

    pub fn new(view: &FolderView) -> Option<Self> {
        let rows: Vec<Row> = view
            .selected_entries()
            .map(|item| {
                let path = &item.path;
                path.file_name()?.to_str()?;
                let extension = if item.kind == Kind::Folder {
                    String::new()
                } else {
                    path.extension()
                        .map(|e| format!(".{}", e.to_string_lossy()))
                        .unwrap_or_default()
                };
                Some(Row {
                    path: path.clone(),
                    id: item.id?,
                    extension,
                })
            })
            .collect::<Option<_>>()?;
        if rows.len() < 2 {
            return None;
        }
        let name = t(view.language, "folder.prefix");
        Some(Self {
            rows,
            occupied: view.items.all.iter().map(|i| i.path.clone()).collect(),
            prefix: TextField::with_text(name, name.chars().count()),
            first: 0,
            language: view.language,
        })
    }
    fn name(&self, index: usize) -> String {
        format!(
            "{}-{:03}{}",
            self.prefix.text().trim(),
            index + 1,
            self.rows[index].extension
        )
    }
    pub fn plan(&self) -> Result<Vec<RenameStep>, String> {
        let prefix = self.prefix.text().trim();
        if prefix.is_empty() || prefix.contains(['/', '\0']) || prefix.chars().any(char::is_control)
        {
            return Err(t(self.language, "desktop.rename_invalid").into());
        }
        self.rows
            .iter()
            .enumerate()
            .map(|(i, row)| {
                let name = self.name(i);
                if name.len() > 255 {
                    return Err(t(self.language, "desktop.rename_invalid").into());
                }
                if self.occupied.contains(&row.path.with_file_name(&name)) {
                    return Err(t(self.language, "desktop.rename_exists").replace("{new}", &name));
                }
                Ok(RenameStep {
                    source: row.path.clone(),
                    identity: row.id,
                    name,
                })
            })
            .collect()
    }
    pub fn key(&mut self, k: KeyPress) -> RenameResult {
        match k.key {
            Key::Escape => return RenameResult::Cancel,
            Key::Return => return RenameResult::Commit(self.prefix.text().to_owned()),
            Key::Up => self.first = self.first.saturating_sub(1),
            Key::Down => self.first += 1,
            Key::PageUp => self.first = self.first.saturating_sub(PAGE),
            Key::PageDown => self.first += PAGE,
            Key::Char('a') if k.ctrl => self.prefix.select_all(),
            _ => match self.prefix.key_with_selection(k) {
                Edit::Ignored => return RenameResult::Nothing,
                Edit::Changed | Edit::Moved => {}
            },
        }
        self.first = self.first.min(self.rows.len().saturating_sub(PAGE));
        RenameResult::Redraw
    }

    pub fn render(&self, fonts: &mut Fonts) -> Canvas {
        let (width, height) = self.size();
        let mut pm = Canvas::new(width.into(), height.into()).expect("fixed size");
        let bottom = f32::from(height);
        let body = label_style();
        let muted = status_style();
        let ink = Style {
            weight: 600,
            ..body
        };
        fill(&mut pm, (0., 0., 536., bottom), theme().bg());
        stroke(&mut pm, (0., 0., 536., bottom), theme().line());
        fonts.draw(
            &mut pm,
            t(self.language, "folder.batch_help"),
            &ink,
            16.,
            12.,
            Some(504.),
        );
        fill_rounded(&mut pm, (16., 40., 504., 32.), 6., theme().link());
        fill_rounded(&mut pm, (17., 41., 502., 30.), 5., theme().panel());
        let before = self.prefix.before_cursor();
        let cursor = fonts.measure(before, &body);
        let x = 25. - (cursor - 476.).max(0.);
        let selected = self.prefix.selection();
        if selected.is_empty() {
            fill(&mut pm, (x + cursor, 47., 1.4, 18.), theme().text());
        } else {
            let left = if before.ends_with(selected) {
                cursor - fonts.measure(selected, &body)
            } else {
                cursor
            };
            fill(
                &mut pm,
                (x + left, 46., fonts.measure(selected, &body), 20.),
                theme().selected(),
            );
        }
        fonts.draw(&mut pm, self.prefix.text(), &body, x, 47., Some(509. - x));
        let end = (self.first + PAGE).min(self.rows.len());
        for i in self.first..end {
            let y = 85. + (i - self.first) as f32 * 30.;
            let row = &self.rows[i];
            let name = self.name(i);
            let conflict = self.occupied.contains(&row.path.with_file_name(&name));
            let original = row.path.file_name().unwrap().to_string_lossy();
            fonts.draw(&mut pm, &original, &body, 17., y, Some(211.));
            fonts.draw(&mut pm, "→", &muted, 235., y, None);
            let style = Style {
                color: if conflict {
                    theme().error()
                } else {
                    theme().link()
                },
                ..body
            };
            fonts.draw(&mut pm, &name, &style, 260., y, Some(250.));
        }
        fill(&mut pm, (16., bottom - 82., 504., 1.), theme().line());
        let conflict = (self.first..end).any(|i| {
            self.occupied
                .contains(&self.rows[i].path.with_file_name(self.name(i)))
        });
        let hint = if conflict {
            "folder.batch_conflict"
        } else {
            "folder.batch_apply"
        };
        let note = Style {
            color: if conflict {
                theme().error()
            } else {
                theme().muted()
            },
            ..muted
        };
        fonts.draw(
            &mut pm,
            t(self.language, hint),
            &note,
            16.,
            bottom - 71.,
            Some(500.),
        );
        let count = format!("{}–{} / {}", self.first + 1, end, self.rows.len());
        fonts.draw(&mut pm, &count, &muted, 16., bottom - 36., Some(180.));
        for (x, w, label, background) in [
            (202., 130., "keys.cancel", theme().panel()),
            (340., 180., "folder.rename", theme().selected()),
        ] {
            fill_rounded(&mut pm, (x, bottom - 44., w, 32.), 6., background);
            let text = t(self.language, label);
            let left = x + ((w - fonts.measure(text, &ink)) / 2.).max(5.);
            fonts.draw(&mut pm, text, &ink, left, bottom - 36., Some(w - 10.));
        }
        pm
    }
}
