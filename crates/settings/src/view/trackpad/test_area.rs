//! A local test surface. Only ordinary pointer events delivered to the settings
//! window participate. No subscription to other windows or persistent history.
use super::*;

#[derive(Default)]
pub(super) struct Counters {
    clicks: [u32; 3],
    down: [Option<Instant>; 3],
    scroll: [u32; 4],
    last: Option<Duration>,
}

impl SettingsView {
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
        let h = (pm.height() as f32 - TITLE_H - 46. - 86.).clamp(244., 328.);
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
            (PAD + 8., y + 32., w - 16.),
        );
        centered(
            pm,
            t(self.lang, "trackpad.test_hint"),
            small_style(),
            (PAD + 8., y + 56., w - 16.),
        );

        let width = (w - 52.) / 3.;
        let top = y + 79.;
        let height = h - 164.;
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
        let row = y + h - 40.;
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
