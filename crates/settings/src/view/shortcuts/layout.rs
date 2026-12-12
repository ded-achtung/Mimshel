//! Six rows of keys in laptop proportions. The extra layer includes the
//! numeric keypad and media keys, including on laptops without a keypad.
use super::*;
use mimshel_core::theme::mix;

const MAIN: [&str; 6] = [
    "Escape F1 F2 F3 F4 F5 F6 F7 F8 F9 F10 F11 F12 Print Delete",
    "grave 1 2 3 4 5 6 7 8 9 0 minus equal BackSpace:2 Home",
    "Tab:1.5 q w e r t y u i o p bracketleft bracketright backslash:1.5 Page_Up",
    "Caps:1.8 a s d f g h j k l semicolon apostrophe Return:2.2 Page_Down",
    "Shift:2.3 z x c v b n m comma period slash Shift:1.7 Up End",
    "Ctrl:1.6 Super:1.6 Alt:1.4 space:5.6 Alt:1.4 Extra:1.4 Left Down Right",
];
const EXTRA: [&str; 6] = [
    "Escape Print Pause Insert Home Page_Up KP_Divide KP_Multiply KP_Subtract",
    "XF86AudioMute XF86AudioLowerVolume XF86AudioRaiseVolume Delete End Page_Down KP_7 KP_8 KP_9",
    "XF86AudioPrev XF86AudioPlay XF86AudioNext Left Up Right KP_4 KP_5 KP_6",
    "XF86MonBrightnessDown XF86MonBrightnessUp XF86Display HomePage:2 Down KP_1 KP_2 KP_3",
    "XF86Mail XF86WWW BackSpace:2 Tab Return KP_0 KP_Decimal KP_Add",
    "Ctrl Super Alt Shift space:2 Extra:1.5 KP_Enter:1.5",
];
const TABS: [&str; 4] = ["keys.all", "panel.apps", "keys.windows", "keys.desktops"];

fn keycap(lang: Language, name: &str, extra: bool) -> String {
    match name {
        "Extra" if extra => "ABC".into(),
        "Extra" => "123".into(),
        "Super" => "Super".into(),
        "Caps" => "Caps".into(),
        "XF86AudioPrev" => "◀◀".into(),
        "XF86AudioNext" => "▶▶".into(),
        "XF86AudioPlay" => "▶ Ⅱ".into(),
        "XF86Display" => "Disp".into(),
        "HomePage" => "⌂".into(),
        key => labels::key_name(lang, key),
    }
}
impl SettingsView {
    fn keys_pitch(&self) -> f32 {
        ((self.size.1 as f32 - 440.) / 20. + 25.)
            .floor()
            .clamp(25., 37.)
    }
    pub(in crate::view) fn list_top(&self) -> f32 {
        if self.page_id() == "shortcuts" {
            TITLE_H + 48. + self.keys_pitch() * 6. + 12. + 34. + 38.
        } else {
            TITLE_H
        }
    }
    fn binding_height(&self) -> f32 {
        if self.size.1 < 500 {
            34.
        } else {
            theme().density(40., 35.)
        }
    }
    fn key_hit(&mut self, r: Rect, target: Target) {
        self.hits
            .push(((SIDEBAR_W + r.0, r.1, r.2, r.3), Hit::Shortcut(target)));
    }

    fn caption(&mut self, pm: &mut Canvas, fonts: &mut Fonts, r: Rect, txt: &str, font: Style) {
        let max = (r.2 - 3.).max(1.);
        let width = self.texts.measure(fonts, txt, &font).min(max);
        self.texts.draw(
            fonts,
            pm,
            txt,
            &font,
            r.0 + (r.2 - width) / 2.,
            r.1 + (r.3 - font.line_height()) / 2.,
            Some(max),
        );
    }

    fn key_button(
        &mut self,
        pm: &mut Canvas,
        fonts: &mut Fonts,
        r: Rect,
        label: &str,
        target: Target,
        primary: bool,
    ) {
        let enabled = !self.shortcuts.busy && (target != Target::Save || self.shortcuts.can_save());
        let hover = enabled && self.hover == Some(Hit::Shortcut(target));
        let base = if primary && enabled {
            theme().accent
        } else {
            theme().panel()
        };
        let ink = if !enabled {
            theme().muted()
        } else if primary {
            [255; 4]
        } else {
            theme().text()
        };
        fill(pm, r, if hover { mix(base, ink, 10) } else { base }, 8.);
        outline(pm, r, theme().line(), 8., 1.);
        self.caption(pm, fonts, r, label, style(12.5, ink, 600));
        if enabled {
            self.key_hit(r, target);
        }
    }

    fn key_rows(&mut self, pm: &mut Canvas, fonts: &mut Fonts, area: Rect, chord: &Chord) {
        let (x, y, w, _) = area;
        let extra = self.shortcuts.extra;
        let rows = if extra { EXTRA } else { MAIN };
        let pitch = self.keys_pitch();
        let surface = if theme().light {
            [228, 233, 241, 255]
        } else {
            [24, 26, 31, 255]
        };
        fill(pm, area, surface, 12.);
        outline(pm, area, theme().line(), 12., 1.);
        let key_width = |spec: &str| {
            spec.split_once(':')
                .and_then(|(_, n)| n.parse::<f32>().ok())
                .unwrap_or(1.)
        };
        for (row, line) in rows.iter().enumerate() {
            let unit = (w - 12.) / line.split_whitespace().map(key_width).sum::<f32>();
            let top = y + 8. + row as f32 * pitch;
            let mut dx = 0.;
            for spec in line.split_whitespace() {
                let name = spec.split(':').next().unwrap_or(spec);
                let start = (dx * unit).round();
                dx += key_width(spec);
                let width = (dx * unit).round() - start - 4.;
                let r = (x + 8. + start, top, width, pitch - 4.);
                let target = if name == "Extra" {
                    Target::Extra
                } else {
                    Target::Key(name)
                };
                let active = chord.key == name || chord.modifiers().any(|m| m == name);
                let hover = self.hover == Some(Hit::Shortcut(target));
                let base = if theme().light {
                    [255; 4]
                } else {
                    [56, 60, 70, 255]
                };
                let special = matches!(
                    name,
                    "Ctrl"
                        | "Alt"
                        | "Shift"
                        | "Super"
                        | "Caps"
                        | "Extra"
                        | "Tab"
                        | "Return"
                        | "BackSpace"
                        | "Escape"
                );
                let bg = if active {
                    theme().accent
                } else if hover {
                    mix(base, theme().accent, 26)
                } else if special {
                    mix(base, surface, 42)
                } else {
                    base
                };
                let fg = if active {
                    [255; 4]
                } else if name == "Caps" {
                    theme().muted()
                } else if name == "Extra" {
                    theme().link()
                } else {
                    theme().text()
                };
                fill(
                    pm,
                    (r.0, r.1 + 1.4, width, r.3),
                    [0, 0, 0, if theme().light { 35 } else { 95 }],
                    5.,
                );
                fill(pm, r, bg, 5.);
                if hover || active {
                    outline(
                        pm,
                        r,
                        if active {
                            alpha([255; 4], 78)
                        } else {
                            theme().accent
                        },
                        5.,
                        1.,
                    );
                }
                let text = if !extra && width < 26. {
                    match name {
                        "Print" => "Prt".into(),
                        "Home" => "↖".into(),
                        "Page_Up" => "⇞".into(),
                        "Page_Down" => "⇟".into(),
                        _ => keycap(self.lang, name, extra),
                    }
                } else {
                    keycap(self.lang, name, extra)
                };
                if self.lang == Language::Ru
                    && !extra
                    && width >= 26.
                    && pitch >= 29.
                    && text.len() == 1
                    && let Some(ch) = text
                        .chars()
                        .next()
                        .and_then(mimshel_core::input::russian_legend)
                {
                    self.texts.draw(
                        fonts,
                        pm,
                        &text,
                        &style(12., fg, 500),
                        r.0 + 4.,
                        r.1 + 1.,
                        None,
                    );
                    let sub = ch.to_uppercase().to_string();
                    let ink = if active { fg } else { theme().muted() };
                    let font = style(10., ink, 450);
                    let dx = self.texts.measure(fonts, &sub, &font);
                    self.texts.draw(
                        fonts,
                        pm,
                        &sub,
                        &font,
                        r.0 + width - dx - 3.,
                        r.1 + r.3 - font.line_height() - 1.,
                        None,
                    );
                    self.key_hit(r, target);
                    continue;
                }
                let mut font = style(
                    if text.chars().count() == 1 { 13. } else { 11.5 },
                    fg,
                    if active { 650 } else { 500 },
                );
                let measured = self.texts.measure(fonts, &text, &font);
                if measured > width - 4. {
                    font.size = ((width - 4.) * font.size / measured).max(8.5);
                }
                self.caption(pm, fonts, r, &text, font);
                if name != "Caps" {
                    self.key_hit(r, target);
                }
            }
        }
    }

    fn shortcut_line(&mut self, pm: &mut Canvas, fonts: &mut Fonts, area: Rect, chord: &Chord) {
        let (x, y, w, _) = area;
        let editing = self.shortcuts.draft.is_some();
        let narrow = w < 460.;
        let buttons = if editing {
            if narrow { 160. } else { 184. }
        } else {
            100.
        };
        let label = self
            .shortcuts
            .bindings
            .get(self.shortcuts.selected)
            .map(|b| labels::label(self.lang, b))
            .unwrap_or_default();
        let font = style(14., theme().text(), 600);
        let desc = labels::display(self.lang, chord);
        let keyfont = style(12., theme().link(), 600);
        let available = w - buttons - 12.;
        let width = (self.texts.measure(fonts, &desc, &keyfont) + 20.).min(available * 0.68);
        let label_width = (available - width - 10.).max(26.);
        self.texts
            .draw(fonts, pm, &label, &font, x, y + 14., Some(label_width));
        if !desc.is_empty() {
            let xx = x + self.texts.measure(fonts, &label, &font).min(label_width) + 10.;
            let badge = (xx, y + 11., width, 26.);
            fill(pm, badge, theme().selected(), 7.);
            self.caption(pm, fonts, badge, &desc, keyfont);
        }
        let bx = x + w - buttons;
        if editing {
            let bw = (buttons - 6.) * 0.44;
            self.key_button(
                pm,
                fonts,
                (bx, y + 8., bw, 31.),
                t(self.lang, "keys.cancel"),
                Target::Cancel,
                false,
            );
            self.key_button(
                pm,
                fonts,
                (bx + bw + 6., y + 8., buttons - bw - 6., 31.),
                t(self.lang, "keys.save"),
                Target::Save,
                true,
            );
        } else {
            self.key_button(
                pm,
                fonts,
                (bx, y + 8., buttons, 31.),
                t(self.lang, "keys.edit"),
                Target::Record,
                true,
            );
        }
    }

    fn feedback(&mut self, pm: &mut Canvas, fonts: &mut Fonts, area: Rect) {
        let (x, y, w, _) = area;
        let tr = |s| t(self.lang, s);
        let editor = &self.shortcuts;
        let msg;
        let mut warn = false;
        let (help, link, target) = if let Some(error) = editor.problem {
            warn = true;
            (tr(error), tr("keys.refresh"), Target::Refresh)
        } else if editor.capture_left > 0 {
            (tr("keys.listen"), "", Target::Extra)
        } else if let Some(c) = editor.draft.as_ref() {
            let detail = if c.key.is_empty() {
                tr("keys.needs_key")
            } else if !c.assignable() {
                warn = true;
                tr("keys.modifier")
            } else if let Some(owner) = editor.conflict(c) {
                warn = true;
                msg = tr("keys.busy").replace("{name}", &labels::label(self.lang, owner));
                &msg
            } else if !editor.can_save() {
                tr("keys.listen")
            } else {
                tr("keys.ready")
            };
            (detail, tr("keys.again"), Target::Record)
        } else {
            (
                tr("keys.help"),
                tr(if editor.extra {
                    "keys.letters"
                } else {
                    "keys.extra"
                }),
                Target::Extra,
            )
        };
        let linkfont = style(12., theme().link(), 600);
        let bw = if link.is_empty() {
            0.
        } else {
            self.texts.measure(fonts, link, &linkfont) + 10.
        };
        self.texts.draw(
            fonts,
            pm,
            help,
            &style(
                12.,
                if warn {
                    theme().error()
                } else {
                    theme().muted()
                },
                400,
            ),
            x + 2.,
            y + 8.,
            Some(w - bw - 6.),
        );
        if bw > 0. {
            let r = (x + w - bw, y, bw, 31.);
            if self.hover == Some(Hit::Shortcut(target)) {
                fill(pm, r, theme().hover(), 6.);
            }
            self.caption(pm, fonts, r, link, linkfont);
            self.key_hit(r, target);
        }
    }

    fn shortcut_tabs(&mut self, pm: &mut Canvas, fonts: &mut Fonts, area: Rect) {
        let (x, y, w, _) = area;
        let total = w - 38.;
        fill(pm, (x, y, total, 30.), theme().panel(), 8.);
        outline(pm, (x, y, total, 30.), theme().line(), 8., 1.);
        let mut left = x;
        for (i, key) in TABS.iter().enumerate() {
            let width = (total * [0.16, 0.30, 0.19, 0.35][i]).round();
            let rect = (left + 2., y + 2., width - 4., 26.);
            let active = self.shortcuts.category == i;
            let hit = Target::Category(i);
            if active || self.hover == Some(Hit::Shortcut(hit)) {
                fill(
                    pm,
                    rect,
                    if active {
                        theme().selected()
                    } else {
                        theme().hover()
                    },
                    6.,
                );
            }
            self.caption(
                pm,
                fonts,
                rect,
                t(self.lang, key),
                style(
                    12.,
                    if active {
                        theme().link()
                    } else {
                        theme().muted()
                    },
                    if active { 600 } else { 450 },
                ),
            );
            self.key_hit(rect, hit);
            left += width;
        }
        self.key_button(
            pm,
            fonts,
            (x + w - 30., y, 30., 30.),
            "↻",
            Target::Refresh,
            false,
        );
    }

    pub(in crate::view) fn draw_shortcuts(&mut self, pm: &mut Canvas, fonts: &mut Fonts) -> f32 {
        let height = pm.height() as f32;
        let w = (pm.width() as f32 - 2. * PAD).clamp(1., 860.);
        let x = (pm.width() as f32 - w) / 2.;
        let top = self.list_top();
        let row = self.binding_height();
        if self.shortcuts.bindings.is_empty() {
            let message = self.shortcuts.problem.unwrap_or(if self.shortcuts.loaded {
                "keys.unavailable"
            } else {
                "keys.loading"
            });
            self.texts.draw(
                fonts,
                pm,
                t(self.lang, message),
                &text_style(),
                x,
                TITLE_H + 12.,
                Some(w),
            );
            if self.shortcuts.loaded {
                self.key_button(
                    pm,
                    fonts,
                    (x, TITLE_H + 50., 120., 32.),
                    t(self.lang, "keys.refresh"),
                    Target::Refresh,
                    false,
                );
            }
            return height;
        }
        let ids = self.shortcuts.indices(self.lang, self.query.text());
        let selected = self.shortcuts.selected;
        if let Some(pos) = ids.iter().position(|&i| i == selected) {
            if self.shortcuts.reveal {
                let start = pos as f32 * row;
                self.scroll = self
                    .scroll
                    .min(start)
                    .max(start + row + 4. - (height - top))
                    .max(0.);
            }
        } else if let Some(&first) = ids.first() {
            self.shortcuts.choose(first);
            self.scroll = 0.;
        }
        self.shortcuts.reveal = false;
        let chord = self
            .shortcuts
            .draft
            .clone()
            .or_else(|| self.shortcuts.current())
            .unwrap_or_default();
        if ids.is_empty() {
            self.texts.draw(
                fonts,
                pm,
                t(self.lang, "settings.no_matches"),
                &value_style(),
                x + 8.,
                top + 12.,
                Some(w - 16.),
            );
        }
        for (position, &i) in ids.iter().enumerate() {
            let y = top + position as f32 * row - self.scroll;
            if y + row <= top || y >= height {
                continue;
            }
            let b = &self.shortcuts.bindings[i];
            let label = labels::label(self.lang, b);
            let name = b
                .chord()
                .map(|c| labels::display(self.lang, &c))
                .unwrap_or_default();
            let selected = i == self.shortcuts.selected;
            let target = Target::Select(i);
            let r = (x, y, w, row - 2.);
            let hover = self.hover == Some(Hit::Shortcut(target));
            if selected || hover {
                fill(
                    pm,
                    r,
                    if selected {
                        theme().selected()
                    } else {
                        theme().hover()
                    },
                    8.,
                );
            } else {
                fill(pm, (x + 10., y + row - 2., w - 20., 1.), theme().line(), 0.);
            }
            let ink = if selected {
                theme().link()
            } else {
                theme().muted()
            };
            let right = style(12.5, ink, if selected { 600 } else { 450 });
            let width = self.texts.measure(fonts, &name, &right).min(w * 0.54);
            let left = if selected {
                text_sel_style()
            } else {
                text_style()
            };
            self.texts.draw(
                fonts,
                pm,
                &label,
                &left,
                x + 13.,
                y + (row - 2. - left.line_height()) / 2.,
                Some(w - width - 42.),
            );
            self.texts.draw(
                fonts,
                pm,
                &name,
                &right,
                x + w - width - 13.,
                y + (row - 2. - right.line_height()) / 2.,
                Some(width + 1.),
            );
            self.key_hit((x, y.max(top), w, (y + row - y.max(top)).max(0.)), target);
        }
        // Paint over scrolled rows. The keyboard and its controls stay put.
        fill(pm, (0., 0., pm.width() as f32, top), theme().bg(), 0.);
        self.shortcut_line(pm, fonts, (x, TITLE_H, w, 48.), &chord);
        let kb_h = self.keys_pitch() * 6. + 12.;
        self.key_rows(pm, fonts, (x, TITLE_H + 48., w, kb_h), &chord);
        self.feedback(pm, fonts, (x, top - 72., w, 34.));
        self.shortcut_tabs(pm, fonts, (x, top - 38., w, 30.));
        top + row * ids.len() as f32 + 8.
    }
}
