//! Как выглядит док: тёмная полупрозрачная полоса со скруглёнными углами
//! (как тема WhiteSur-Dark для Plank), значки, точки под запущенными,
//! разделитель и подпись над значком под указателем.

use mimshel_render::Canvas;
use std::time::Instant;

use mimshel_icons::Icons;
use mimshel_text::{Fonts, Style};
use tiny_skia::{FillRule, FilterQuality, PixmapPaint, Rect, Stroke, Transform};

use crate::Dock;
use crate::layout::{ARROW, PAD_BOTTOM, PAD_X, SEPARATOR};
use mimshel_widgets::shape::{circle, paint, rounded};

use mimshel_core::theme::{alpha, current as theme};
const RADIUS: f32 = 18.0;
fn tip_style() -> Style {
    Style {
        size: 14.0,
        color: theme().text(),
        weight: 400,
    }
}

impl Dock {
    /// Рисует окно дока (ширина экрана × [`Dock::window_height`]).
    pub fn render(&self, fonts: &mut Fonts, icons: &mut Icons, now: Instant) -> Canvas {
        let w = self.screen_w.max(1.0) as u32;
        let h = self.window_height();
        let mut pm = Canvas::new(w, h).expect("размер не нулевой");
        let hidden = self.hidden_at(now);
        if hidden >= 1.0 || self.items.is_empty() {
            return pm;
        }
        let hf = h as f32;
        let bottom = self.bar_bottom(hf, hidden);
        let top = bottom - self.bar_height();
        let (slots, bar_x, bar_w) = self.slots_at(self.pointer);

        if let Some(r) = rounded(bar_x, top, bar_w, self.bar_height(), RADIUS) {
            pm.fill_path(
                &r,
                &paint(alpha(theme().panel(), 220)),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
        if let Some(r) = rounded(
            bar_x + 0.5,
            top + 0.5,
            bar_w - 1.0,
            self.bar_height() - 1.0,
            RADIUS - 0.5,
        ) {
            let stroke = Stroke {
                width: 1.0,
                ..Stroke::default()
            };
            pm.stroke_path(
                &r,
                &paint(theme().line()),
                &stroke,
                Transform::identity(),
                None,
            );
        }

        let page = self.page();
        if page.paged() {
            let side = PAD_X + ARROW / 2.0;
            let cy = (bottom + top) / 2.0;
            for (cx, arrow, enabled) in [
                (bar_x + side, "‹", page.start > 0),
                (bar_x + bar_w - side, "›", page.end < page.total),
            ] {
                let style = Style {
                    size: 23.0,
                    weight: 600,
                    color: if enabled {
                        theme().text()
                    } else {
                        theme().off()
                    },
                };
                let x = cx - fonts.measure(arrow, &style) / 2.0;
                fonts.draw(
                    &mut pm,
                    arrow,
                    &style,
                    x,
                    cy - style.line_height() / 2.0,
                    None,
                );
            }
        }
        let mut hovered = None;
        let dragged = self.drag.map(|d| d.index);
        for s in &slots {
            let item = &self.items[s.item];
            if s.separator_before {
                let x = (s.x - SEPARATOR / 2.0).round();
                fill_rect(
                    &mut pm,
                    x,
                    top + 10.0,
                    1.0,
                    self.bar_height() - 20.0,
                    theme().off(),
                );
            }
            // Перетаскиваемый значок едет за мышью в своём окне, здесь — пустое место.
            if Some(s.item) == dragged {
                continue;
            }
            let jump = self.bounce(&item.key, now) * self.look.icon as f32;
            let ix = s.center() - s.size / 2.0;
            let iy = bottom - PAD_BOTTOM - s.size - jump;
            self.draw_icon(&mut pm, fonts, icons, item, (ix, iy, s.size));
            if let Some(&percent) = self.progress.get(&item.key) {
                let w = s.size.max(12.0);
                let x = s.center() - w / 2.0;
                let y = bottom - PAD_BOTTOM - 5.0;
                fill_rect(&mut pm, x, y, w, 4.0, theme().bg());
                fill_rect(
                    &mut pm,
                    x,
                    y,
                    w * percent as f32 / 100.0,
                    4.0,
                    theme().accent,
                );
            }
            if item.windows.len() > 1 && s.size >= 26.0 {
                let count = if item.windows.len() > 99 {
                    "99+".into()
                } else {
                    item.windows.len().to_string()
                };
                let style = Style {
                    size: 11.0,
                    weight: 600,
                    color: theme().text(),
                };
                let width = fonts.measure(&count, &style);
                let cx = ix + s.size - 5.0;
                let cy = iy + 6.0;
                let bw = (width + 10.0).max(18.0);
                if let Some(badge) = rounded(cx - bw / 2.0, cy - 9.0, bw, 18.0, 9.0) {
                    pm.fill_path(
                        &badge,
                        &paint(theme().selected()),
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                    fonts.draw(&mut pm, &count, &style, cx - width / 2.0, cy - 7.0, None);
                }
            }
            if !item.windows.is_empty() {
                let dot = circle(s.center(), bottom - 5.0, 2.5);
                if let Some(dot) = dot {
                    pm.fill_path(
                        &dot,
                        &paint(theme().text()),
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
            }
            if let Some(px) = self.pointer
                && px >= s.x
                && px < s.x + s.w
            {
                hovered = Some((s, iy));
            }
        }

        // Подпись над значком под указателем (не при открытом меню).
        if let Some((s, icon_top)) = hovered.filter(|_| !self.popup_open && dragged.is_none()) {
            let name = &self.items[s.item].name;
            let (bw, bh) = tip_size(fonts, name);
            let bx = (s.center() - bw / 2.0)
                // A label wider than a narrow screen: `clamp` panics on
                // min > max, and a panic here ends the service.
                .clamp(4.0, (self.screen_w - bw - 4.0).max(4.0))
                .round();
            let by = (icon_top - bh - 10.0).max(0.0).round();
            tip(&mut pm, fonts, name, bx, by);
        }
        pm
    }

    /// One rendering path for the dock and the icon following the pointer.
    fn draw_icon(
        &self,
        pm: &mut Canvas,
        fonts: &mut Fonts,
        icons: &mut Icons,
        item: &crate::Item,
        (x, y, size): (f32, f32, f32),
    ) {
        let icon = item
            .app
            .as_ref()
            .and_then(|app| app.icon.as_deref())
            .and_then(|name| icons.get(name, self.max_icon()))
            .or_else(|| item.windows.iter().find_map(|&w| self.window_icon(w)));
        if let Some(icon) = icon {
            let k = size / icon.width() as f32;
            let t = Transform::from_scale(k, k).post_translate(x, y);
            let quality = PixmapPaint {
                quality: FilterQuality::Bicubic,
                ..PixmapPaint::default()
            };
            pm.draw_pixmap(0, 0, icon.as_ref(), &quality, t, None);
            return;
        }
        Self::draw_initial(pm, fonts, &item.name, x, y, size);
    }

    pub(crate) fn draw_initial(
        pm: &mut Canvas,
        fonts: &mut Fonts,
        name: &str,
        x: f32,
        y: f32,
        size: f32,
    ) {
        let pad = size * 0.07;
        if let Some(tile) = rounded(
            x + pad,
            y + pad,
            size - 2.0 * pad,
            size - 2.0 * pad,
            size * 0.19,
        ) {
            pm.fill_path(
                &tile,
                &paint(theme().selected()),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
        let label = name
            .chars()
            .find(|c| c.is_alphanumeric())
            .unwrap_or('?')
            .to_uppercase()
            .to_string();
        let style = Style {
            size: size * 0.51,
            weight: 600,
            color: theme().text(),
        };
        let left = x + (size - fonts.measure(&label, &style)) / 2.0;
        fonts.draw(
            pm,
            &label,
            &style,
            left,
            y + (size - style.line_height()) / 2.0,
            Some(size),
        );
    }

    /// Картинка перетаскиваемого значка (для окна, которое едет за мышью) и
    /// где в ней середина иконки. Утащен прочь закреплённый — над ним «Удалить».
    pub fn drag_image(&self, fonts: &mut Fonts, icons: &mut Icons) -> Option<(Canvas, (f32, f32))> {
        let item = self.items.get(self.drag?.index)?;
        let size = self.max_icon() as f32;
        let label = self
            .drag_removes()
            .then_some(mimshel_core::i18n::t(self.language, "dock.remove"));
        let (tw, th) = label.map_or((0.0, 0.0), |t| tip_size(fonts, t));
        let top = if label.is_some() { th + 8.0 } else { 0.0 };
        let w = size.max(tw).ceil();
        let mut pm = Canvas::new(w as u32, (top + size).ceil() as u32)?;
        self.draw_icon(&mut pm, fonts, icons, item, ((w - size) / 2.0, top, size));
        if let Some(text) = label {
            tip(&mut pm, fonts, text, ((w - tw) / 2.0).round(), 0.0);
        }
        Some((pm, (w / 2.0, top + size / 2.0)))
    }
}

/// Сколько длится «облачко», когда значок убрали из дока.
pub const POOF: std::time::Duration = std::time::Duration::from_millis(300);

/// Кадр «облачка» размером `size`: `t` от 0 до 1 — ход анимации. Клубы
/// разлетаются от середины, растут и тают.
pub fn poof_image(size: u32, t: f32) -> Canvas {
    let s = size as f32;
    let t = t.clamp(0.0, 1.0);
    let mut pm = Canvas::new(size.max(1), size.max(1)).expect("размер не нулевой");
    let alpha = ((1.0 - t) * 230.0) as u8;
    let spread = s * (0.10 + 0.22 * t);
    let r = s * (0.13 + 0.10 * t);
    let puffs = 7;
    let mut draw = |x: f32, y: f32, r: f32| {
        if let Some(c) = circle(x, y, r) {
            pm.fill_path(
                &c,
                &paint([0xee, 0xee, 0xee, alpha]),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    };
    for k in 0..puffs {
        let a = k as f32 * std::f32::consts::TAU / puffs as f32 + t * 0.6;
        draw(
            s / 2.0 + spread * a.cos(),
            s / 2.0 + 0.8 * spread * a.sin(),
            r,
        );
    }
    draw(s / 2.0, s / 2.0, r * 1.2);
    pm
}

/// Размер подписи (тёмной плашки с текстом).
fn tip_size(fonts: &mut Fonts, text: &str) -> (f32, f32) {
    let tw = fonts.measure(text, &tip_style()).min(400.0);
    (tw + 20.0, tip_style().line_height() + 8.0)
}

/// Подпись с левым верхним углом в `(x, y)`.
fn tip(pm: &mut Canvas, fonts: &mut Fonts, text: &str, x: f32, y: f32) {
    let (bw, bh) = tip_size(fonts, text);
    if let Some(r) = rounded(x, y, bw, bh, 7.0) {
        pm.fill_path(
            &r,
            &paint(theme().popup()),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    if let Some(r) = rounded(x + 0.5, y + 0.5, bw - 1.0, bh - 1.0, 6.5) {
        let stroke = Stroke {
            width: 1.0,
            ..Stroke::default()
        };
        pm.stroke_path(
            &r,
            &paint(theme().line()),
            &stroke,
            Transform::identity(),
            None,
        );
    }
    fonts.draw(pm, text, &tip_style(), x + 10.0, y + 4.0, Some(bw - 19.0));
}

fn fill_rect(pm: &mut Canvas, x: f32, y: f32, w: f32, h: f32, c: [u8; 4]) {
    if let Some(r) = Rect::from_xywh(x, y, w, h) {
        pm.fill_rect(r, &paint(c), Transform::identity(), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{dock, window};

    #[test]
    fn poof_fades_out() {
        let lit = |pm: &Canvas| pm.pixels().iter().filter(|p| p.alpha() > 20).count();
        let start = poof_image(64, 0.0);
        let mid = poof_image(64, 0.5);
        assert!(lit(&start) > 500 && lit(&mid) > 500);
        assert_eq!(lit(&poof_image(64, 1.0)), 0, "в конце не видно");
    }

    #[test]
    fn missing_launcher_and_theme_still_draw_a_drag_icon() {
        let mut fonts = Fonts::new("Inter");
        let mut icons = Icons::with_dirs("none", vec![], vec![]);
        let mut d = dock();
        for i in [0, 1] {
            if i == 1 {
                d.items[i].app.as_mut().unwrap().icon = None;
            }
            d.start_drag(i, 700.0, d.window_height() as f32 - 30.0);
            let (pm, _) = d.drag_image(&mut fonts, &mut icons).unwrap();
            assert!(pm.pixels().iter().filter(|p| p.alpha() > 100).count() > 500);
            d.cancel_drag();
        }
    }

    #[test]
    fn renders_bar_dot_and_tooltip() {
        let mut fonts = Fonts::new("Inter");
        let mut icons = Icons::with_dirs("none", vec![], vec![]);
        let now = Instant::now();
        let mut d = dock();
        d.set_windows(vec![(window(7, "firefox", "firefox"), None)]);
        let pm = d.render(&mut fonts, &mut icons, now);
        assert_eq!((pm.width(), pm.height()), (1600, d.window_height()));
        let bar = d.bar_rect(d.window_height());
        // Полоса тёмная полупрозрачная, над ней пусто.
        let inside = pm.pixel(bar.x as u32 + 5, bar.y as u32 + 30).unwrap();
        assert!(inside.alpha() > 150 && inside.red() < 60);
        assert_eq!(pm.pixel(bar.x as u32 + 30, 2).unwrap().alpha(), 0);
        // Точка под Firefox (второй значок).
        let (slots, ..) = d.slots_at(None);
        let dot = pm
            .pixel(slots[1].center() as u32, (bar.y + bar.h as i32 - 5) as u32)
            .unwrap();
        assert!(dot.red() > 200, "{}", dot.red());

        // Подпись появляется над значком под указателем.
        d.set_pointer(Some(slots[0].center()));
        let pm = d.render(&mut fonts, &mut icons, now);
        let lit = (0..bar.y as u32)
            .flat_map(|y| (0..1600).map(move |x| (x, y)))
            .filter(|&(x, y)| pm.pixel(x, y).unwrap().alpha() > 200)
            .count();
        assert!(lit > 500, "{lit}");

        // Спрятан — пусто.
        d.slide_to(true, now);
        d.settle(now + crate::SLIDE);
        let pm = d.render(&mut fonts, &mut icons, now + crate::SLIDE);
        assert!(pm.pixmap().data().iter().all(|&b| b == 0));
    }
}
