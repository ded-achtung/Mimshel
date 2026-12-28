//! Only the latest gesture summary and local pointer counters are kept.
use super::*;
use mimshel_core::trackpad::{Outcome, Sample};

#[derive(Default)]
pub(super) struct Counters {
    clicks: [u32; 3],
    down: [Option<Instant>; 3],
    scroll: [u32; 4],
    last: Option<Duration>,
    sample: Option<Sample>,
}

impl SettingsView {
    pub fn gesture_test(&self) -> Option<(u32, u32)> {
        if self.page_id() != "trackpad" || self.pad.tab != TEST || self.finding {
            return None;
        }
        let swipe = self.value("trackpad.sensitivity").parse().unwrap_or(50);
        Some((
            swipe,
            self.value("trackpad.pinch_sensitivity")
                .parse()
                .unwrap_or(swipe),
        ))
    }

    pub fn test_gesture(&mut self, sample: Sample) -> Action {
        if self.gesture_test().is_none() {
            return Action::Nothing;
        }
        self.pad.test.sample = Some(sample);
        self.pad.started = theme().motion.then(Instant::now);
        self.pad.progress = if self.pad.started.is_some() { 0. } else { 0.65 };
        self.page_drawn = None;
        Action::Redraw
    }

    fn draw_sample(&mut self, pm: &mut Canvas, fonts: &mut Fonts, y: f32, w: f32) {
        let s = self.pad.test.sample;
        let (heading, explain) = match s {
            Some(result) => (
                result.direction.map_or("trackpad.sample", Gesture::key),
                match result.outcome {
                    Outcome::Detected => "trackpad.detected",
                    Outcome::Short => "trackpad.short",
                    Outcome::Diagonal => "trackpad.diagonal",
                    Outcome::Cancelled => "trackpad.cancelled",
                    Outcome::Unsupported => "trackpad.unsupported",
                },
            ),
            None if !self.env.trackpad => ("trackpad.sample", "trackpad.unavailable"),
            None => ("trackpad.try_swipe", "trackpad.no_action"),
        };
        fill(pm, (PAD, y, w, 82.), appearance::card(), 14.);
        let offset = if let Some(g) = s.and_then(|sample| sample.direction) {
            draw_surface(pm, PAD + 65., y + 40., 106., Some(g), self.pad.progress);
            136.
        } else {
            16.
        };
        let room = w - offset - 16.;
        let left = PAD + offset;
        self.texts.draw(
            fonts,
            pm,
            t(self.lang, heading),
            &header_style(),
            left,
            y + 11.,
            Some(room),
        );
        self.texts.draw(
            fonts,
            pm,
            t(self.lang, explain),
            &small_style(),
            left,
            y + 35.,
            Some(room),
        );
        fill(pm, (left, y + 62., room, 5.), theme().line(), 2.5);
        if let Some(s) = s {
            let progress = (s.amount as f32 / s.threshold.max(1) as f32).min(1.);
            if progress > 0. {
                fill(
                    pm,
                    (left, y + 62., room * progress, 5.),
                    theme().accent,
                    2.5,
                );
            }
        }
    }

    pub fn pointer_down(&mut self, x: f32, y: f32, button: u8, at: Instant) -> Action {
        if self.pad.tab == TEST
            && self.page_id() == "trackpad"
            && self.confirm.is_none()
            && self.open.is_none()
            && self.hit(x, y) == Some(Hit::PadTest)
        {
            let counts = &mut self.pad.test;
            match button {
                1..=3 => {
                    let i = usize::from(button - 1);
                    if counts.down[i].is_some() {
                        return Action::Nothing;
                    }
                    counts.down[i] = Some(at);
                    counts.clicks[i] = counts.clicks[i].saturating_add(1);
                }
                4..=7 => {
                    let step = &mut counts.scroll[usize::from(button - 4)];
                    *step = step.saturating_add(1);
                }
                _ => return Action::Nothing,
            }
            self.page_drawn = None;
            return Action::Redraw;
        }
        if button == 3
            && self.confirm.is_none()
            && self.editing.is_none()
            && self.open.is_none()
            && self.history.preview.is_empty()
            && let Some(Hit::Control(i) | Hit::Number(i) | Hit::Inline(i, _)) = self.hit(x, y)
        {
            return self.pin(i);
        }
        match button {
            1 => self.press(x, y),
            4 | 5 => self.wheel(x, button == 5),
            _ => Action::Nothing,
        }
    }

    pub fn pointer_up(&mut self, button: u8, at: Instant) -> Action {
        // Finish a press even if the pointer left the card while held.
        if (1..=3).contains(&button)
            && let Some(start) = self.pad.test.down[usize::from(button - 1)].take()
        {
            self.pad.test.last = Some(at.saturating_duration_since(start));
            self.page_drawn = None;
            return Action::Redraw;
        }
        if button == 1 {
            self.release()
        } else {
            Action::Nothing
        }
    }

    pub(in crate::view) fn reset_pad_test(&mut self) -> Action {
        self.pad.test = Counters::default();
        self.page_drawn = None;
        Action::Redraw
    }

    pub(super) fn draw_pad_test(&mut self, pm: &mut Canvas, fonts: &mut Fonts, y: f32) -> f32 {
        let w = pm.width() as f32 - 2. * PAD;
        self.draw_sample(pm, fonts, y, w);
        let y = y + 92.;
        let h = (pm.height() as f32 - TITLE_H - 46. - 92. - 70.).clamp(174., 310.);
        let compact = h < 226.;
        let rect = (PAD, y, w, h);
        let counts = &self.pad.test;
        let active = self.hover == Some(Hit::PadTest);
        let card = appearance::card();
        fill(
            pm,
            rect,
            mix(card, theme().accent, if active { 17 } else { 6 }),
            15.,
        );
        outline(
            pm,
            rect,
            alpha(theme().accent, if active { 164 } else { 68 }),
            15.,
            1.5,
        );
        self.hits.push(((SIDEBAR_W + PAD, y, w, h), Hit::PadTest));

        let mut centered =
            |pm: &mut Canvas, text: &str, font: Style, (x, cy, width): (f32, f32, f32)| {
                let tw = self.texts.measure(fonts, text, &font);
                self.texts.draw(
                    fonts,
                    pm,
                    text,
                    &font,
                    x + (width - tw).max(0.) / 2.,
                    cy - font.line_height() / 2.,
                    Some(width),
                );
            };
        centered(
            pm,
            t(self.lang, "trackpad.test_title"),
            style(16., theme().text(), 600),
            (PAD + 8., y + if compact { 19. } else { 32. }, w - 16.),
        );
        centered(
            pm,
            t(self.lang, "trackpad.test_hint"),
            small_style(),
            (PAD + 8., y + if compact { 40. } else { 56. }, w - 16.),
        );

        let width = (w - 52.) / 3.;
        let top = y + if compact { 57. } else { 79. };
        let height = h - if compact { 101. } else { 153. };
        for (i, key) in [
            "trackpad.test_left",
            "trackpad.test_middle",
            "trackpad.test_right",
        ]
        .iter()
        .enumerate()
        {
            let x = PAD + 16. + i as f32 * (width + 10.);
            let pressed = counts.down[i].is_some();
            let tile = (x, top, width, height);
            fill(
                pm,
                tile,
                if pressed {
                    mix(card, theme().accent, 28)
                } else {
                    card
                },
                12.,
            );
            outline(
                pm,
                tile,
                if pressed {
                    theme().accent
                } else {
                    theme().line()
                },
                12.,
                if pressed { 2. } else { 1. },
            );
            centered(
                pm,
                t(self.lang, key),
                if pressed {
                    text_sel_style()
                } else {
                    header_style()
                },
                (x, top + height * 0.28, width),
            );
            centered(
                pm,
                &counts.clicks[i].to_string(),
                style(26., theme().text(), 600),
                (x, top + height * 0.65, width),
            );
        }
        let row = y + h - if compact { 22. } else { 37. };
        let col = (w - 32.) / 5.;
        centered(
            pm,
            t(self.lang, "trackpad.test_scroll"),
            header_style(),
            (PAD + 14., row, col + 6.),
        );
        for (i, arrow) in ["↑", "↓", "←", "→"].iter().enumerate() {
            let x = PAD + 16. + (i + 1) as f32 * col;
            let color = if counts.scroll[i] == 0 {
                theme().muted()
            } else {
                theme().link()
            };
            centered(
                pm,
                &format!("{arrow}  {}", counts.scroll[i]),
                style(15., color, 600),
                (x, row, col),
            );
        }
        let status = if counts.down.iter().any(Option::is_some) {
            t(self.lang, "trackpad.test_hold").to_string()
        } else {
            let duration = counts
                .last
                .map(|d| {
                    let ms = match d.as_millis() {
                        0 => "<1".into(),
                        n => n.to_string(),
                    };
                    t(self.lang, "trackpad.test_ms").replace("{n}", &ms)
                })
                .unwrap_or_else(|| "—".into());
            format!("{}   {duration}", t(self.lang, "trackpad.test_last"))
        };
        let reset = t(self.lang, "trackpad.test_reset");
        let bw = self.texts.measure(fonts, reset, &text_style()) + 32.;
        let by = y + h + 16.;
        self.texts.draw(
            fonts,
            pm,
            &status,
            &text_style(),
            PAD + 4.,
            by + 6.,
            Some(w - bw - 12.),
        );
        self.button(
            pm,
            fonts,
            (PAD + w - bw, by, bw, 30.),
            reset,
            Hit::ResetPadTest,
            false,
        );
        by + 36.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::tests::{at, drawn, view};

    #[test]
    fn gesture_results_are_local_and_disappear_on_exit() {
        let mut v = view();
        v.show_page("trackpad");
        let s = Sample {
            direction: Some(Gesture::FourDown),
            fingers: 4,
            amount: 84,
            threshold: 58,
            outcome: Outcome::Detected,
        };
        assert_eq!(v.test_gesture(s), Action::Nothing);
        v.pad_tab(TEST);
        assert_eq!(v.gesture_test(), Some((50, 50)));
        assert_eq!(v.test_gesture(s), Action::Redraw);
        drawn(&mut v);
        assert_eq!(v.pad.test.sample, Some(s));
        v.reset_pad_test();
        assert_eq!(v.pad.test.sample, None);
        v.test_gesture(s);
        v.pad_tab(0);
        assert!(v.gesture_test().is_none());
        assert_eq!(v.test_gesture(s), Action::Nothing);
        assert!(v.pad.test.sample.is_none());
    }
    #[test]
    fn trackpad_test_counts_only_inside_and_resets_locally() {
        let mut v = view();
        v.show_page("trackpad");
        drawn(&mut v);
        let (x, y) = at(&v, Hit::PadTab(TEST));
        let start = Instant::now();
        v.pointer_down(x, y, 1, start);
        v.pointer_up(1, start);
        drawn(&mut v);
        assert!(!v.animating_preview());
        assert_eq!(v.pad.test.clicks, [0; 3]);
        let (x, y) = at(&v, Hit::PadTest);
        v.pointer_down(x, 10., 3, start);
        v.pointer_down(x, 10., 5, start);
        assert_eq!(v.pad.test.clicks, [0; 3]);
        assert_eq!(v.pad.test.scroll, [0; 4]);
        for btn in 1..=7 {
            assert_eq!(v.pointer_down(x, y, btn, start), Action::Redraw);
        }
        assert_eq!(v.pointer_down(x, y, 3, start), Action::Nothing);
        assert_eq!(v.pad.test.clicks, [1; 3]);
        assert_eq!(v.pad.test.scroll, [1; 4]);
        assert_eq!(v.scroll, 0.);
        v.leave();
        for btn in [2, 3, 1] {
            v.pointer_up(btn, start + Duration::from_millis(413));
        }
        assert_eq!(v.pad.test.down, [None; 3]);
        assert_eq!(v.pad.test.last, Some(Duration::from_millis(413)));
        let (rx, ry) = at(&v, Hit::ResetPadTest);
        assert_eq!(v.pointer_down(rx, ry, 1, start), Action::Redraw);
        assert_eq!(v.pad.test.clicks, [0; 3]);
        assert_eq!(v.pad.test.scroll, [0; 4]);
        assert_eq!(v.pad.test.last, None);
        v.pointer_down(x, y, 1, start);
        v.key(KeyPress::plain(Key::Left));
        assert_eq!(v.pad.test.down, [None; 3]);
        assert_eq!(v.pointer_up(1, start), Action::Nothing);
        v.key(KeyPress::plain(Key::Right));
        assert_eq!(v.pad.test.clicks, [0; 3]);
        drawn(&mut v);
        v.pointer_down(x, y, 2, start);
        assert_eq!(v.pad.test.clicks, [0, 1, 0]);
        v.show_page("appearance");
        assert_eq!(v.pad.test.clicks, [0; 3]);
    }
}
