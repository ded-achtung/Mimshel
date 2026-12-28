//! Summary, repair confirmation and the disclosure list for Diagnostics.
use super::*;
use mimshel_core::theme::mix;

struct Painter<'a> {
    pm: &'a mut Canvas,
    fonts: &'a mut Fonts,
    texts: &'a mut Texts,
    hits: &'a mut Vec<(Rect, Hit)>,
    hover: Option<Hit>,
    lang: Language,
    enabled: bool,
}

impl SettingsView {
    fn diagnostic_painter<'a>(
        &'a mut self,
        pm: &'a mut Canvas,
        fonts: &'a mut Fonts,
    ) -> Painter<'a> {
        Painter {
            pm,
            fonts,
            texts: &mut self.texts,
            hits: &mut self.hits,
            hover: self.hover,
            lang: self.lang,
            enabled: !self.diagnostics.busy,
        }
    }

    pub(in crate::view) fn health_header(
        &mut self,
        pm: &mut Canvas,
        fonts: &mut Fonts,
        title: f32,
    ) {
        let right = pm.width() as f32 - PAD;
        let mut p = self.diagnostic_painter(pm, fonts);
        let width = p.button_width(Target::Check).min(right - PAD - title - 12.);
        p.button((right - width, 14., width, 30.), Target::Check);
    }

    pub(in crate::view) fn draw_health(&mut self, pm: &mut Canvas, fonts: &mut Fonts) -> f32 {
        let lang = self.lang;
        let w = (pm.width() as f32 - 2. * PAD).clamp(1., 740.);
        let x = (pm.width() as f32 - w) / 2.;
        let top = TITLE_H - self.scroll;
        let q = self.query.text().trim().to_lowercase();
        let state = &self.diagnostics;
        let mut p = Painter {
            pm,
            fonts,
            lang,
            texts: &mut self.texts,
            hits: &mut self.hits,
            hover: self.hover,
            enabled: !state.busy,
        };
        let (total, failed) = state.counts();
        let height = theme().density(134., 118.);
        p.summary((x, top, w, height), state, total, failed);
        let mut y = top + height + 12.;
        if total == 0 {
            return y;
        }
        if state.fixable && !state.busy {
            y += p.repair((x, y, w, 0.), state.confirming) + 10.;
        }
        p.toolbar((x, y, w, 34.), state, failed);
        y += 38.;

        let row_h = theme().density(52., 44.);
        let mut details = Vec::new();
        let mut full = 0.;
        let mut reveal = None;
        for (i, section) in state.sections.iter().take(state.visible()).enumerate() {
            if state.reveal && state.focus == Some(i) {
                reveal = Some((y + full, row_h + if section.expanded { 58. } else { 0. }));
            }
            full += row_h;
            let mut rows = Vec::new();
            if section.expanded {
                let mut first_match = true;
                for check in &section.checks {
                    if state.issues_only && check.ok {
                        continue;
                    }
                    let row = p.detail(check, &q, w - 84.);
                    if state.reveal && state.focus == Some(i) && first_match && row.found {
                        reveal = Some((y + full, row.height + 8.));
                        first_match = false;
                    }
                    full += row.height;
                    rows.push(row);
                }
                full += 8.;
            }
            details.push(rows);
        }
        p.card((x, y, w, full));
        let bottom = p.pm.height() as f32;
        for (i, rows) in details.into_iter().enumerate() {
            if y + row_h > TITLE_H && y < bottom {
                if i > 0 {
                    fill(p.pm, (x + 49., y, w - 64., 1.), theme().line(), 0.);
                }
                p.section(
                    (x, y, w, row_h),
                    &state.sections[i],
                    i,
                    state.focus == Some(i),
                );
            }
            y += row_h;
            if rows.is_empty() {
                continue;
            }
            for row in rows {
                if y + row.height > TITLE_H && y < bottom {
                    p.draw_detail((x + 40., y, w - 50., row.height), &row);
                }
                y += row.height;
            }
            y += 8.;
        }
        let label = t(lang, "settings.summary");
        let width = p.texts.measure(p.fonts, label, &text_style()) + 24.;
        let r = (x, y + 8., width, 30.);
        if r.1 < bottom {
            fill(p.pm, r, theme().toolbar(), 7.);
            p.text(
                label,
                style(13., theme().link(), 550),
                x + 12.,
                y + 14.,
                width - 16.,
            );
            p.hit(r, Target::Summary);
        }
        y += 42.;
        self.diagnostics.reveal = false;
        // render() repeats the page pass if the target lies outside the viewport.
        let end = y + self.scroll + 12.;
        if let Some((at, h)) = reveal {
            if at < TITLE_H {
                self.scroll += at - TITLE_H;
            } else if at + h > bottom {
                self.scroll += at + h - bottom;
            }
        }
        end - self.scroll
    }
}

struct Detail {
    related: Option<&'static str>,
    ok: bool,
    found: bool,
    lines: Vec<String>,
    hint: Vec<String>,
    height: f32,
}

impl Painter<'_> {
    fn hit(&mut self, r: Rect, target: Target) {
        if self.enabled {
            self.hits
                .push(((SIDEBAR_W + r.0, r.1, r.2, r.3), Hit::Health(target)));
        }
    }

    fn card(&mut self, r: Rect) {
        let (x, y, w, h) = r;
        fill(self.pm, (x, y + 1.5, w, h), [0, 0, 0, 13], 13.);
        fill(self.pm, r, appearance::card(), 13.);
        outline(
            self.pm,
            r,
            alpha(theme().text(), if theme().light { 28 } else { 17 }),
            13.,
            1.,
        );
    }

    fn text(&mut self, s: &str, font: Style, x: f32, y: f32, width: f32) {
        self.texts
            .draw(self.fonts, self.pm, s, &font, x, y, Some(width.max(1.)));
    }

    fn summary(&mut self, r: Rect, state: &State, total: usize, failed: usize) {
        self.card(r);
        let (x, y, w, h) = r;
        let tr = |key| t(self.lang, key);
        let narrow = w < 475.;
        let middle = y + h / 2.;
        let left = x + if narrow { 139. } else { 180. };
        let room = w + x - left - 12.;
        let pending = state.busy || !state.completed;
        let title = if state.repairing {
            tr("health.fixing")
        } else if pending {
            tr("health.checking")
        } else if total == 0 {
            tr("health.empty")
        } else if failed > 0 {
            tr("health.warning")
        } else {
            tr("health.ok")
        };
        let detail = if pending {
            tr("health.wait").to_owned()
        } else if total == 0 {
            tr("health.retry").to_owned()
        } else {
            tr("health.count")
                .replace("{total}", &total.to_string())
                .replace("{ok}", &(total - failed).to_string())
        };
        let time = !pending && !state.checked_at.is_empty();
        let top = middle - if time { 39. } else { 25. };
        let good = (!pending).then_some(total > 0 && failed == 0);
        artwork::computer(
            self.pm,
            x + if narrow { 68. } else { 87. },
            middle,
            if narrow { 88. } else { 114. },
            good,
        );
        self.text(
            title,
            style(if narrow { 18. } else { 20. }, theme().text(), 700),
            left,
            top,
            room,
        );
        self.text(
            &detail,
            style(if narrow { 12.5 } else { 13.5 }, theme().text(), 450),
            left,
            top + 31.,
            room,
        );
        if time {
            artwork::clock(self.pm, left + 6.5, top + 65.);
            self.text(
                &state.checked_at,
                small_style(),
                left + 20.,
                top + 57.,
                room - 20.,
            );
        }
    }

    fn button_label(&self, target: Target) -> &'static str {
        t(
            self.lang,
            match target {
                Target::Check => "health.check",
                Target::Offer => "health.offer",
                Target::Repair => "health.fix",
                Target::Cancel => "action.cancel",
                _ => unreachable!(),
            },
        )
    }

    fn button_width(&mut self, target: Target) -> f32 {
        self.texts
            .measure(
                self.fonts,
                self.button_label(target),
                &style(12.5, theme().text(), 600),
            )
            .ceil()
            + if target == Target::Check { 47. } else { 28. }
    }

    fn button(&mut self, r: Rect, target: Target) {
        let (x, y, w, h) = r;
        let primary = self.enabled && target != Target::Cancel;
        let base = if primary {
            theme().accent
        } else {
            theme().panel()
        };
        let fg = if primary {
            [255; 4]
        } else if self.enabled {
            theme().text()
        } else {
            theme().muted()
        };
        let hover = self.enabled && self.hover == Some(Hit::Health(target));
        fill(self.pm, r, if hover { mix(base, fg, 12) } else { base }, 8.);
        outline(self.pm, r, theme().line(), 8., 1.);
        let icon = if target == Target::Check { 20. } else { 0. };
        let font = style(12.5, fg, 600);
        let label = self.button_label(target);
        let text_w = self
            .texts
            .measure(self.fonts, label, &font)
            .min(w - icon - 8.);
        let tx = x + (w - text_w + icon) / 2.;
        if icon > 0. {
            artwork::refresh(self.pm, tx - 14., y + h / 2., fg);
        }
        self.text(
            label,
            font,
            tx,
            y + (h - font.line_height()) / 2.,
            text_w + 1.,
        );
        self.hit(r, target);
    }

    fn repair(&mut self, (x, y, w, _): Rect, confirm: bool) -> f32 {
        if !confirm {
            let bw = self.button_width(Target::Offer);
            self.card((x, y, w, 52.));
            self.text(
                t(self.lang, "health.repair"),
                text_sel_style(),
                x + 15.,
                y + 17.,
                w - bw - 40.,
            );
            self.button((x + w - bw - 12., y + 11., bw, 30.), Target::Offer);
            return 52.;
        }
        let lines = self.texts.wrap(
            self.fonts,
            t(self.lang, "health.explain"),
            &small_style(),
            w - 30.,
        );
        let h = 89. + HINT_H * lines.len() as f32;
        self.card((x, y, w, h));
        self.text(
            t(self.lang, "health.confirm"),
            text_sel_style(),
            x + 15.,
            y + 12.,
            w - 30.,
        );
        for (i, line) in lines.iter().enumerate() {
            self.text(
                line,
                small_style(),
                x + 15.,
                y + 34. + i as f32 * HINT_H,
                w - 30.,
            );
        }
        let mut edge = x + w - 12.;
        for target in [Target::Repair, Target::Cancel] {
            let width = self.button_width(target);
            self.button((edge - width, y + h - 42., width, 30.), target);
            edge -= width + 8.;
        }
        h
    }

    fn toolbar(&mut self, (x, y, w, h): Rect, state: &State, failed: usize) {
        let mut right = x + w + 2.;
        let mut link = |this: &mut Self, key, target| {
            let label = t(this.lang, key);
            let font = style(
                12.,
                if this.enabled {
                    theme().link()
                } else {
                    theme().muted()
                },
                550,
            );
            let width = this.texts.measure(this.fonts, label, &font) + 12.;
            let r = (right - width, y + 3., width, h - 6.);
            if this.enabled && this.hover == Some(Hit::Health(target)) {
                fill(this.pm, r, theme().hover(), 6.);
            }
            this.text(label, font, r.0 + 6., y + 9., width - 10.);
            this.hit(r, target);
            right -= width + 8.;
        };
        let heading = if state.issues_only {
            link(self, "health.every", Target::Issues);
            t(self.lang, "health.problems").replace("{n}", &failed.to_string())
        } else {
            link(
                self,
                if state.all_open() {
                    "health.collapse"
                } else {
                    "health.expand"
                },
                Target::ExpandAll,
            );
            if failed > 0 {
                link(self, "health.issues", Target::Issues);
            }
            t(self.lang, "health.groups").to_owned()
        };
        self.text(&heading, header_style(), x + 3., y + 9., right - x - 5.);
    }

    fn section(&mut self, r: Rect, section: &Section, i: usize, focus: bool) {
        let (x, y, w, h) = r;
        let target = Target::Toggle(i);
        let cy = y + h / 2.;
        if self.enabled && (focus || self.hover == Some(Hit::Health(target))) {
            fill(
                self.pm,
                (x + 4., y + 4., w - 8., h - 8.),
                if focus {
                    theme().selected()
                } else {
                    theme().hover()
                },
                9.,
            );
        }
        symbols::badge(self.pm, section.icon, x + 15., cy - 11.);
        let n = section.checks.len();
        let count = format!("{} / {}", n - section.failed, n);
        let ok = section.failed == 0;
        let font = style(
            12.5,
            if ok { theme().muted() } else { theme().error() },
            if ok { 450 } else { 600 },
        );
        let count_w = self.texts.measure(self.fonts, &count, &font);
        let left = x + w - 69. - count_w;
        let name = t(self.lang, section.name);
        let title = style(if w < 475. { 13. } else { 13.5 }, theme().text(), 500);
        self.text(
            name,
            title,
            x + 49.,
            cy - title.line_height() / 2.,
            left - x - 56.,
        );
        self.text(
            &count,
            font,
            left,
            cy - font.line_height() / 2.,
            count_w + 2.,
        );
        artwork::mark(self.pm, x + w - 48., cy, 8.5, ok);
        artwork::chevron(self.pm, x + w - 21., cy, section.expanded);
        self.hit(r, target);
    }

    fn detail(&mut self, check: &HealthCheck, q: &str, width: f32) -> Detail {
        let lines = self
            .texts
            .wrap(self.fonts, &check.label, &detail_style(check.ok), width);
        let hint = if check.ok {
            Vec::new()
        } else {
            self.texts
                .wrap(self.fonts, &check.hint, &small_style(), width)
        };
        let related = (!check.ok && setting(check.part).is_some()).then_some(check.part);
        Detail {
            related,
            height: 14.
                + if related.is_some() { 26. } else { 0. }
                + lines.len().max(1) as f32 * 17.
                + if hint.is_empty() {
                    0.
                } else {
                    4. + hint.len() as f32 * HINT_H
                },
            found: matches_check(check, q),
            ok: check.ok,
            lines,
            hint,
        }
    }

    fn draw_detail(&mut self, r: Rect, detail: &Detail) {
        let (x, y, w, _) = r;
        if detail.found || !detail.ok {
            let color = if detail.found {
                theme().selected()
            } else {
                alpha(theme().error(), 16)
            };
            fill(self.pm, (x, y + 1., w, r.3 - 2.), color, 7.);
        }
        artwork::mark(self.pm, x + 12., y + 15., 6.5, detail.ok);
        let mut top = y + 7.;
        for line in &detail.lines {
            self.text(line, detail_style(detail.ok), x + 25., top, w - 34.);
            top += 17.;
        }
        top += 4.;
        for hint in &detail.hint {
            self.text(hint, small_style(), x + 25., top, w - 34.);
            top += HINT_H;
        }
        if let Some(part) = detail.related {
            let label = t(self.lang, "settings.open_related");
            self.text(
                label,
                style(12.5, theme().link(), 600),
                x + 25.,
                top + 3.,
                w - 34.,
            );
            self.hit((x + 18., top, w - 22., 23.), Target::Related(part));
        }
    }
}

fn detail_style(ok: bool) -> Style {
    if ok {
        style(12.5, theme().text(), 400)
    } else {
        style(12.5, theme().error(), 600)
    }
}
