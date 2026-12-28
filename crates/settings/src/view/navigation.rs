//! Sidebar, search results and proportional scroll bars.
use super::*;

pub(super) const SEARCH_H: f32 = 55.;
const EDGE: f32 = 5.;

#[derive(Clone, Copy)]
pub(super) struct Scroll {
    side: bool,
    start: f32,
    offset: f32,
    ratio: f32,
    range: f32,
}

impl SettingsView {
    fn scroll_geometry(&self, side: bool) -> Option<(f32, f32, f32, f32)> {
        let start = if side { SEARCH_H } else { self.list_top() };
        let (offset, full) = if side {
            (self.side_scroll, self.side_h)
        } else {
            (self.scroll, self.content_h)
        };
        let visible = self.size.1 as f32 - start;
        let range = full - start - visible;
        if range <= 0.5 || visible < 50. {
            return None;
        }
        let track = visible - 2. * EDGE;
        let thumb = (visible / (full - start) * track).max(28.).min(track - 1.);
        let ratio = range / (track - thumb);
        Some((start + EDGE + offset / ratio, thumb, ratio, range))
    }
    pub(super) fn scroll_bar(&self, pm: &mut Canvas, side: bool) {
        if let Some((pos, height, _, _)) = self.scroll_geometry(side) {
            let x = if side { SIDEBAR_W } else { pm.width() as f32 };
            fill(pm, (x - 7., pos, 4., height), theme().off(), 2.);
        }
    }
    pub(super) fn grab_scroll(&mut self, x: f32, y: f32) -> bool {
        let side = x < SIDEBAR_W;
        let edge = if side { SIDEBAR_W } else { self.size.0 as f32 };
        if edge - x > 10. || y < if side { SEARCH_H } else { self.list_top() } {
            return false;
        }
        let Some((pos, height, ratio, range)) = self.scroll_geometry(side) else {
            return false;
        };
        let offset = if side {
            &mut self.side_scroll
        } else {
            &mut self.scroll
        };
        if y < pos || y > pos + height {
            *offset = (*offset + (y - pos - height / 2.) * ratio).clamp(0., range);
        }
        self.scrolling = Some(Scroll {
            side,
            start: y,
            offset: *offset,
            ratio,
            range,
        });
        true
    }
    pub(super) fn move_scroll(&mut self, drag: Scroll, y: f32) -> Action {
        let to = (drag.offset + (y - drag.start) * drag.ratio).clamp(0., drag.range);
        let offset = if drag.side {
            &mut self.side_scroll
        } else {
            &mut self.scroll
        };
        if *offset == to {
            return Action::Nothing;
        }
        *offset = to;
        Action::Redraw
    }

    pub(super) fn draw_sidebar(&mut self, pm: &mut Canvas, fonts: &mut Fonts, _icons: &mut Icons) {
        let h = self.size.1 as f32;
        fill(pm, (0., 0., SIDEBAR_W, h), theme().panel(), 0.);
        let query = self.search_term();
        let pins = if query.is_empty() {
            self.favorite_rows()
        } else {
            Vec::new()
        };
        let mut y = SEARCH_H
            + if pins.is_empty() {
                0.
            } else {
                SIDE_HEADER + pins.len() as f32 * 29. + 8.
            };
        let mut entries = Vec::new();
        let mut group = None;
        let active = if self.finding && !query.is_empty() {
            self.result()
        } else {
            Some(self.page)
        };
        for (i, page) in self.pages.iter().enumerate() {
            if !self.matches_page(page, &query) {
                continue;
            }
            let header = if matches!(page.kind, PageKind::Link(_)) {
                t(self.lang, "settings.group.external")
            } else if page.system {
                t(self.lang, "settings.group.system")
            } else {
                "Mimshel"
            };
            let title = (group != Some(header)).then_some(header);
            if title.is_some() {
                if group.is_some() {
                    y += 8.;
                }
                y += SIDE_HEADER;
                group = title;
            }
            let sub = if !query.is_empty()
                && let PageKind::Rows(groups) = &page.kind
            {
                groups
                    .iter()
                    .flat_map(|g| &g.rows)
                    .find(|r| Self::matches_row(r, &query))
                    .map(|r| r.label.as_str())
                    .filter(|s| *s != page.title)
            } else {
                None
            };
            let height = theme().density(34., 29.) + if sub.is_some() { 15. } else { 0. };
            if self.reveal_side && active == Some(i) {
                if y + height > h + self.side_scroll - 6. {
                    self.side_scroll = y + height - h + 6.;
                }
                if y < SEARCH_H + self.side_scroll {
                    self.side_scroll = y - SEARCH_H;
                }
            }
            entries.push((i, title, sub, y, height));
            y += height + 2.;
        }
        self.reveal_side = false;
        self.side_h = y + 10.;
        self.side_scroll = self.side_scroll.clamp(0., (self.side_h - h).max(0.));
        if !pins.is_empty() {
            let mut y = SEARCH_H - self.side_scroll;
            self.texts.draw(
                fonts,
                pm,
                t(self.lang, "settings.pins"),
                &header_style(),
                20.,
                y + 4.,
                Some(SIDEBAR_W - 40.),
            );
            y += SIDE_HEADER;
            for (p, i, label) in pins {
                let r = (SIDE_PAD, y, SIDEBAR_W - 2. * SIDE_PAD, 28.);
                let hit = Hit::Favorite(p, i);
                if self.hover == Some(hit) {
                    fill(pm, r, theme().hover(), 7.);
                }
                self.texts.draw(
                    fonts,
                    pm,
                    &format!("★  {label}"),
                    &text_style(),
                    20.,
                    y + 5.,
                    Some(SIDEBAR_W - 38.),
                );
                self.side_hits.push((r, hit));
                y += 29.;
            }
        }
        if entries.is_empty() {
            for (key, dy, font) in [
                ("settings.no_matches", 20., text_sel_style()),
                ("settings.no_results_hint", 43., value_style()),
            ] {
                self.texts.draw(
                    fonts,
                    pm,
                    t(self.lang, key),
                    &font,
                    20.,
                    SEARCH_H + dy,
                    Some(SIDEBAR_W - 36.),
                );
            }
        }
        for (i, title, sub, top, height) in entries {
            let y = top - self.side_scroll;
            if y + height < SEARCH_H || y - SIDE_HEADER > h {
                continue;
            }
            if let Some(title) = title {
                self.texts.draw(
                    fonts,
                    pm,
                    title,
                    &header_style(),
                    SIDE_PAD + 10.,
                    y - SIDE_HEADER + 4.,
                    Some(SIDEBAR_W - 40.),
                );
            }
            let r = (SIDE_PAD, y, SIDEBAR_W - 2. * SIDE_PAD, height);
            let selected = active == Some(i);
            let hover = self.hover == Some(Hit::Page(i));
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
            }
            let cy = y + height / 2.;
            let page = &self.pages[i];
            symbols::badge(pm, page.id, SIDE_PAD + 8., (cy - 11.).round());
            let tx = SIDE_PAD + 39.;
            let link = matches!(page.kind, PageKind::Link(_));
            let max = Some(SIDEBAR_W - tx - SIDE_PAD - if link { 25. } else { 7. });
            let font = if selected {
                text_sel_style()
            } else {
                text_style()
            };
            self.texts.draw(
                fonts,
                pm,
                &page.title,
                &font,
                tx,
                cy - font.line_height() / 2. - if sub.is_some() { 7. } else { 0. },
                max,
            );
            if let Some(label) = sub {
                self.texts
                    .draw(fonts, pm, label, &small_style(), tx, cy + 3., max);
            }
            if link {
                symbols::external(pm, SIDEBAR_W - SIDE_PAD - 13., cy);
            }
            self.side_hits.push((r, Hit::Page(i)));
        }
        fill(pm, (0., 0., SIDEBAR_W, SEARCH_H), theme().panel(), 0.);
        let r = (SIDE_PAD + 2., 12., SIDEBAR_W - 2. * SIDE_PAD - 4., 34.);
        fill(pm, r, theme().bg(), 9.);
        outline(
            pm,
            r,
            if self.finding {
                theme().accent
            } else {
                theme().line()
            },
            9.,
            if self.finding { 1.8 } else { 1. },
        );
        symbols::lens(pm, r.0 + 17., 29.);
        let blank = self.query.is_empty();
        let placeholder = blank && !self.finding;
        let value = if placeholder {
            t(self.lang, "settings.find")
        } else {
            self.query.text()
        };
        let width = r.2 - if placeholder { 82. } else { 62. };
        self.texts.draw(
            fonts,
            pm,
            value,
            &if placeholder {
                value_style()
            } else {
                text_style()
            },
            r.0 + 31.,
            20.,
            Some(width),
        );
        if self.finding {
            let dx = self
                .texts
                .measure(fonts, self.query.before_cursor(), &text_style())
                .min(width);
            fill(pm, (r.0 + 31. + dx, 20., 1.4, 18.), theme().link(), 0.);
        }
        self.side_hits
            .push(((0., 0., SIDEBAR_W, SEARCH_H), Hit::Find));
        if placeholder {
            let key = style(10., theme().muted(), 500);
            let x = r.0 + r.2 - 47.;
            fill(pm, (x, 19., 40., 20.), theme().panel(), 5.);
            self.texts
                .draw(fonts, pm, "Ctrl F", &key, x + 6., 22., Some(32.));
        } else if !blank {
            self.texts.draw(
                fonts,
                pm,
                "×",
                &text_sel_style(),
                SIDEBAR_W - 33.,
                20.,
                None,
            );
            self.side_hits
                .push(((SIDEBAR_W - 42., 12., 30., 34.), Hit::Clear));
        }
        self.scroll_bar(pm, true);
        fill(pm, (SIDEBAR_W - 1., 0., 1., h), theme().line(), 0.);
    }
}
