//! Кратковременный индикатор громкости и подсветки.
use std::time::{Duration, Instant};

use mimshel_core::i18n::{Language, t};
use mimshel_render::Canvas;
use mimshel_text::{Fonts, Style};
use mimshel_widgets::shape::{paint, rounded};
use tiny_skia::{FillRule, Transform};

use crate::platform::{Display, Popup, Result};

const WIDTH: u16 = 250;
const HEIGHT: u16 = 62;
const LIFETIME: Duration = Duration::from_millis(1500);

enum Level {
    Volume { percent: u32, muted: bool },
    Brightness(u32),
}

pub struct LevelOsd {
    popup: Popup,
    visible: Option<(Instant, Canvas)>,
    pub language: Language,
    volume: Option<(u32, bool)>,
    brightness: Option<u32>,
}

impl LevelOsd {
    pub fn new(display: &Display, language: Language) -> Result<Self> {
        Ok(Self {
            popup: display.create_popup("level-osd")?,
            visible: None,
            language,
            volume: None,
            brightness: None,
        })
    }

    pub fn owns(&self, window: u32) -> bool {
        self.popup.id() == window
    }

    pub fn deadline(&self) -> Option<Instant> {
        self.visible.as_ref().map(|(at, _)| *at)
    }

    pub fn expire(&mut self, display: &Display) -> Result<()> {
        if self.deadline().is_some_and(|at| Instant::now() >= at) {
            self.popup.hide_passive(display)?;
            self.visible = None;
        }
        Ok(())
    }

    pub fn repaint(&self, display: &Display) -> Result<()> {
        if let Some((_, frame)) = &self.visible {
            self.popup.present(display, frame)?;
        }
        Ok(())
    }

    pub fn sound(
        &mut self,
        display: &Display,
        fonts: &mut Fonts,
        value: Option<(u32, bool)>,
    ) -> Result<()> {
        let previous = std::mem::replace(&mut self.volume, value);
        if let (Some(old), Some((percent, muted))) = (previous, value)
            && old != (percent, muted)
        {
            self.show(display, fonts, Level::Volume { percent, muted })?;
        }
        Ok(())
    }

    pub fn backlight(
        &mut self,
        display: &Display,
        fonts: &mut Fonts,
        value: Option<u32>,
        from_key: bool,
    ) -> Result<()> {
        let previous = std::mem::replace(&mut self.brightness, value);
        // Первый снимок ядра задаёт исходный уровень. Явное уведомление Xfce
        // можно показать сразу, даже когда ядро не сообщает об изменениях.
        if let Some(percent) = value
            && (previous.is_some() || from_key)
            && previous != value
        {
            self.show(display, fonts, Level::Brightness(percent))?;
        }
        Ok(())
    }

    fn show(&mut self, display: &Display, fonts: &mut Fonts, level: Level) -> Result<()> {
        let (key, percent) = match level {
            Level::Volume { muted: true, .. } => ("osd.muted", 0),
            Level::Volume { percent, .. } => ("control.sound", percent),
            Level::Brightness(percent) => ("osd.brightness", percent),
        };
        let (left, top, sw, sh) = display.primary_area();
        let width = u32::from(WIDTH).min(sw);
        let height = u32::from(HEIGHT);
        let Some(mut frame) = Canvas::new(width, height) else {
            return Ok(());
        };
        let w = width as f32;
        let theme = mimshel_core::theme::current();
        let ink = theme.text();
        let mut fill = |x, y, w, h, r, color| {
            if w > 0.0
                && let Some(path) = rounded(x, y, w, h, r)
            {
                frame.fill_path(
                    &path,
                    &paint(color),
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        };
        fill(0.0, 0.0, w, height as f32, 16.0, theme.popup());
        let track = (w - 36.0).max(0.0);
        fill(18.0, 41.0, track, 6.0, 3.0, theme.off());
        fill(
            18.0,
            41.0,
            track * percent.min(100) as f32 / 100.0,
            6.0,
            3.0,
            theme.accent,
        );
        let style = Style {
            size: 15.0,
            weight: 600,
            color: ink,
        };
        let value = format!("{percent}%");
        let value_x = (w - 18.0 - fonts.measure(&value, &style)).max(0.0);
        fonts.draw(
            &mut frame,
            t(self.language, key),
            &style,
            18.0,
            12.0,
            Some((value_x - 28.0).max(0.0)),
        );
        fonts.draw(&mut frame, &value, &style, value_x, 12.0, None);

        let x = left + (sw.saturating_sub(width) / 2) as i32;
        let y = top + sh.saturating_sub(height + 88) as i32;
        self.popup
            .show_passive(display, x as i16, y as i16, width as u16, HEIGHT)?;
        self.popup.pass_through(display)?;
        self.visible = Some((Instant::now() + LIFETIME, frame));
        self.repaint(display)
    }
}
