//! A short on-demand preview, rendered entirely in points. Timers stop at
//! the last frame and are never armed if the user disabled motion.
use super::*;
use mimshel_core::theme::mix;
use mimshel_core::trackpad::{Gesture, Rules};
use std::time::{Duration, Instant};

mod test_area;

const TEST: usize = 3;

#[derive(Default)]
pub(super) struct Preview {
    pub tab: usize,
    selected: Option<Gesture>,
    started: Option<Instant>,
    progress: f32,
    test: test_area::Counters,
}

impl Preview {
    pub fn visible(&self, key: &str) -> bool {
        self.tab != 0 || gesture_for_row(key).is_none_or(|g| g.fingers() == self.fingers())
    }

    fn fingers(&self) -> u32 {
        self.selected.map_or(3, Gesture::fingers)
    }

    pub fn select(&mut self, tab: usize) {
        if self.tab != tab {
            self.test = test_area::Counters::default();
        }
        self.tab = tab;
        self.selected = match tab {
            0 => Some(Gesture::Up),
            1 => Some(Gesture::Pinch),
            _ => None,
        };
        self.replay();
    }
    fn replay(&mut self) {
        self.started = (self.tab != TEST && theme().motion).then(Instant::now);
        self.progress = if self.started.is_some() { 0. } else { 0.65 };
    }
}

fn gesture_for_row(key: &str) -> Option<Gesture> {
    if let Some(rule) = key.strip_prefix("manage.swipe.") {
        Gesture::from_key(rule.split_once('.')?.0)
    } else {
        Gesture::from_key(key)
    }
}

/// Keep global controls intact. The UI can display inherited bindings without
/// persisting a second copy, so future global changes still take effect.
pub(super) fn swipe_rows(
    lang: Language,
    pages: &mut [Page],
    values: &mut HashMap<String, String>,
    running: &[String],
) {
    let Some(page) = pages.iter_mut().find(|p| p.id == "trackpad") else {
        return;
    };
    let PageKind::Rows(groups) = &mut page.kind else {
        return;
    };
    let rows = &mut groups[0].rows;
    let rules = Rules::parse(
        values
            .get("trackpad.rules")
            .into_iter()
            .flat_map(|s| s.split(','))
            .map(str::trim)
            .filter(|s| !s.is_empty()),
    )
    .unwrap_or_default();
    let apps = running
        .iter()
        .map(String::as_str)
        .chain(rules.apps())
        .collect::<std::collections::BTreeSet<_>>();
    values.retain(|key, _| !key.starts_with("manage.swipe."));
    let scope = "local.swipe_app";
    if let Some(app) = values.get(scope).filter(|s| !s.is_empty()).cloned() {
        if apps.contains(app.as_str()) {
            for row in rows.iter_mut() {
                let Some(g) = gesture_for_row(&row.key) else {
                    continue;
                };
                if let Control::Choice(options) = &mut row.control {
                    options.insert(0, ("inherit".into(), t(lang, "trackpad.inherit").into()));
                    row.key = format!("manage.swipe.{}.{app}", g.short());
                    values.insert(
                        row.key.clone(),
                        rules.get(&app, g).map_or("inherit", |a| a.name()).into(),
                    );
                }
            }
        } else {
            values.remove(scope);
        }
    }
    if apps.is_empty() {
        return;
    }
    let mut options = vec![(String::new(), t(lang, "trackpad.all_apps").into())];
    options.extend(apps.into_iter().map(|app| (app.into(), app.into())));
    rows.insert(
        1,
        Row {
            key: scope.into(),
            label: t(lang, "trackpad.app").into(),
            hint: None,
            control: Control::Choice(options),
        },
    );
}

impl SettingsView {
    pub fn set_swipe_apps(&mut self, apps: Vec<String>) -> bool {
        if self.swipe_apps == apps {
            return false;
        }
        self.swipe_apps = apps;
        self.rebuild();
        true
    }

    pub(super) fn pad_fingers(&mut self, n: u32) -> Action {
        if self.pad.fingers() == n {
            return Action::Nothing;
        }
        let action = self.pad_tab(0);
        if n == 4 {
            self.pad.selected = Some(Gesture::FourUp);
        }
        action
    }

    pub fn animating_preview(&self) -> bool {
        self.page_id() == "trackpad"
            && self.pad.started.is_some()
            && self.scroll < 172.
            && theme().motion
    }
    pub fn advance_preview(&mut self) {
        if let Some(start) = self.pad.started {
            let time = start.elapsed().as_secs_f32();
            let phase = (time / 0.85).min(1.);
            self.pad.progress = phase * phase * (3. - 2. * phase);
            if start.elapsed() >= Duration::from_millis(850) {
                self.pad.started = None;
            }
            self.page_drawn = None;
        }
    }

    pub(super) fn pad_tab(&mut self, tab: usize) -> Action {
        self.pad.select(tab);
        self.focus = None;
        // A motion can follow the click in the same event batch. Old row
        // targets would preview the previous group before the next frame.
        self.hits.retain(|(_, hit)| {
            matches!(hit, Hit::PadTab(_)) || (tab == 0 && matches!(hit, Hit::PadFingers(_)))
        });
        self.open = None;
        self.hover = None;
        self.drag = None;
        self.scroll = 0.;
        self.page_drawn = None;
        Action::Redraw
    }

    pub(super) fn preview_row(&mut self, index: usize, repeat: bool) {
        if self.page_id() != "trackpad" {
            return;
        }
        let Some(g) = self
            .rows()
            .get(index)
            .and_then(|row| gesture_for_row(&row.key))
        else {
            return;
        };
        if repeat || self.pad.selected != Some(g) {
            self.pad.selected = Some(g);
            self.replay_pad();
        }
    }
    pub(super) fn replay_pad(&mut self) -> Action {
        self.pad.replay();
        self.page_drawn = None;
        Action::Redraw
    }

    fn segments<const N: usize>(
        &mut self,
        pm: &mut Canvas,
        fonts: &mut Fonts,
        y: f32,
        items: [(&str, Hit); N],
        selected: Hit,
    ) {
        let w = pm.width() as f32 - 2. * PAD;
        let usable = w - 6.;
        let font = style(12.5, theme().text(), 600);
        let widths =
            items.map(|(key, _)| self.texts.measure(fonts, t(self.lang, key), &font) + 12.);
        let total = widths.iter().sum::<f32>();
        let mut x = PAD + 3.;
        fill(pm, (PAD, y, w, 34.), theme().panel(), 10.);
        for ((key, hit), need) in items.into_iter().zip(widths) {
            let tab_w = if total > usable {
                need * usable / total
            } else {
                need + (usable - total) / N as f32
            };
            let r = (x, y + 3., tab_w, 28.);
            let active = hit == selected;
            if active {
                fill(
                    pm,
                    r,
                    if theme().light {
                        [255; 4]
                    } else {
                        mix(theme().panel(), theme().text(), 16)
                    },
                    8.,
                );
                outline(pm, r, theme().line(), 8., 1.);
            } else if self.hover == Some(hit) {
                fill(pm, r, theme().hover(), 8.);
            }
            let label = t(self.lang, key);
            let mut font = style(
                12.5,
                if active {
                    theme().text()
                } else {
                    theme().muted()
                },
                if active { 600 } else { 500 },
            );
            if self.texts.measure(fonts, label, &font) > tab_w - 10. {
                font.size = 11.;
            }
            let width = self.texts.measure(fonts, label, &font);
            self.texts.draw(
                fonts,
                pm,
                label,
                &font,
                x + ((tab_w - width) / 2.).max(4.),
                y + (34. - font.line_height()) / 2.,
                Some(tab_w - 8.),
            );
            self.hits.push(((x + SIDEBAR_W, r.1, r.2, r.3), hit));
            x += tab_w;
        }
    }

    pub(super) fn draw_pad(&mut self, pm: &mut Canvas, fonts: &mut Fonts, y: f32) -> f32 {
        let w = pm.width() as f32 - 2. * PAD;
        let compact = w < 470.;
        self.segments(
            pm,
            fonts,
            y,
            [
                ("trackpad.gestures", Hit::PadTab(0)),
                (
                    if compact {
                        "trackpad.zoom_short"
                    } else {
                        "trackpad.zoom"
                    },
                    Hit::PadTab(1),
                ),
                (
                    if compact {
                        "trackpad.pointer_short"
                    } else {
                        "trackpad.pointer"
                    },
                    Hit::PadTab(2),
                ),
                ("trackpad.test", Hit::PadTab(TEST)),
            ],
            Hit::PadTab(self.pad.tab),
        );
        let y = y + 46.;
        if self.pad.tab == TEST {
            return self.draw_pad_test(pm, fonts, y);
        }
        let r = (PAD, y, w, 138.);
        fill(
            pm,
            r,
            mix(
                appearance::card(),
                theme().accent,
                if theme().light { 7 } else { 10 },
            ),
            15.,
        );
        outline(pm, r, alpha(theme().accent, 54), 15., 1.);
        let device_w = if w < 470. { 144. } else { 174. };
        let cx = PAD + device_w / 2. + 15.;
        draw_surface(
            pm,
            cx,
            y + 69.,
            device_w,
            self.pad.selected,
            self.pad.progress,
        );
        let x = PAD + device_w + 33.;
        let room = PAD + w - x - 10.;
        let (heading, subtitle) = if let Some(g) = self.pad.selected {
            let scoped = self.value(&format!(
                "manage.swipe.{}.{}",
                g.short(),
                self.value("local.swipe_app")
            ));
            let binding = if matches!(scoped, "" | "inherit") {
                self.value(g.key())
            } else {
                scoped
            };
            let action = format!("trackpad.{binding}");
            let label = if self.value("trackpad.enabled") == "false" {
                t(self.lang, "trackpad.paused")
            } else if !self.env.trackpad {
                t(self.lang, "trackpad.unavailable")
            } else {
                t(self.lang, &action)
            };
            (t(self.lang, g.key()).to_string(), label.to_string())
        } else {
            let name = self.value("device.pad.name");
            (
                if name.is_empty() {
                    t(self.lang, "settings.trackpad")
                } else {
                    name
                }
                .to_string(),
                t(self.lang, "trackpad.hint").to_string(),
            )
        };
        let heading_style = style(if w < 470. { 14. } else { 16. }, theme().text(), 600);
        self.texts
            .draw(fonts, pm, &heading, &heading_style, x, y + 21., Some(room));
        let info = style(13., theme().muted(), 400);
        let lines = self.texts.wrap(fonts, &subtitle, &info, room);
        for (i, line) in lines.iter().take(2).enumerate() {
            self.texts.draw(
                fonts,
                pm,
                line,
                &info,
                x,
                y + 49. + i as f32 * 17.,
                Some(room),
            );
        }
        if theme().motion {
            let label = t(self.lang, "trackpad.replay");
            let bw = (self.texts.measure(fonts, label, &header_style()) + 36.).min(room);
            let button = (x, y + 90., bw, 28.);
            fill(
                pm,
                button,
                if self.hover == Some(Hit::Replay) {
                    theme().hover()
                } else {
                    alpha(theme().accent, 31)
                },
                14.,
            );
            let mut play = PathBuilder::new();
            play.move_to(x + 12., y + 99.);
            play.line_to(x + 20., y + 104.);
            play.line_to(x + 12., y + 109.);
            play.close();
            if let Some(shape) = play.finish() {
                pm.fill_path(
                    &shape,
                    &paint(theme().link()),
                    tiny_skia::FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
            self.texts.draw(
                fonts,
                pm,
                label,
                &style(12., theme().link(), 600),
                x + 26.,
                y + 96.,
                Some(bw - 30.),
            );
            self.hits.push(((SIDEBAR_W + PAD, y, w, 138.), Hit::Replay));
        }
        let y = y + 150.;
        if self.pad.tab == 0 {
            self.segments(
                pm,
                fonts,
                y,
                [
                    ("trackpad.three", Hit::PadFingers(3)),
                    ("trackpad.four", Hit::PadFingers(4)),
                ],
                Hit::PadFingers(self.pad.fingers()),
            );
            y + 44.
        } else {
            y
        }
    }
}

fn draw_surface(pm: &mut Canvas, cx: f32, cy: f32, w: f32, g: Option<Gesture>, progress: f32) {
    use Gesture::*;
    let h = w * 0.615;
    let x = cx - w * 0.5;
    let y = cy - h * 0.5;
    let face = if theme().light {
        [247, 250, 255, 255]
    } else {
        [67, 75, 92, 255]
    };
    fill(pm, (x, y + 4., w, h), [0, 0, 0, 34], 12.);
    fill(pm, (x, y + 2., w, h), mix(face, [0, 0, 0, 255], 28), 12.);
    fill(pm, (x, y, w, h), face, 12.);
    outline(pm, (x, y, w, h), alpha(theme().text(), 68), 12., 1.);
    fill(
        pm,
        (x + 6., y + h - 12., w - 12., 1.),
        alpha(theme().text(), 36),
        0.,
    );
    let (n, dx, dy) = match g {
        Some(Up) => (3, 0., -33.),
        Some(Down) => (3, 0., 33.),
        Some(Left) => (3, -44., 0.),
        Some(Right) => (3, 44., 0.),
        Some(FourUp) => (4, 0., -33.),
        Some(FourDown) => (4, 0., 33.),
        Some(FourLeft) => (4, -44., 0.),
        Some(FourRight) => (4, 44., 0.),
        Some(Spread | Pinch) => (2, 0., 0.),
        None => (1, 46., -25.),
    };
    for i in 0..n {
        let offset = i as f32 - (n - 1) as f32 / 2.;
        let gap = if n == 2 { 53. } else { 21. };
        let (mx, my) = if matches!(g, Some(Left | Right | FourLeft | FourRight)) {
            (cx, cy - 5. + offset * if n == 4 { 16. } else { 20. })
        } else {
            (cx + offset * gap, cy - 6. + offset.abs() * 3.)
        };
        let dx = match g {
            Some(Pinch) => -offset * 62.,
            Some(Spread) => offset * 62.,
            _ => dx,
        };
        let (sx, sy) = (mx - dx / 2., my - dy / 2.);
        let (ex, ey) = (sx + dx, sy + dy);
        let (vx, vy) = (dx / dx.hypot(dy), dy / dx.hypot(dy));
        let mut path = PathBuilder::new();
        path.move_to(sx, sy);
        path.line_to(ex, ey);
        for side in [-1., 1.] {
            path.move_to(ex - vx * 5. + side * vy * 4., ey - vy * 5. - side * vx * 4.);
            path.line_to(ex, ey);
        }
        line(pm, path, alpha(theme().link(), 201), 1.9);
        // Keep the arrowhead visible when the animation comes to rest.
        let (px, py) = (
            sx + (dx - 14. * vx) * progress,
            sy + (dy - 14. * vy) * progress,
        );
        symbols::dot(pm, px, py, 10., alpha(theme().accent, 55));
        symbols::dot(pm, px, py, 7.5, [255; 4]);
        symbols::dot(pm, px, py, 5.9, theme().accent);
    }
}
