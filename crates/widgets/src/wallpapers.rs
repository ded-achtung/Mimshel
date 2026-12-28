//! Shared wallpaper thumbnails for the desktop popover and Settings.
use crate::shape::{circle, paint, rounded};
use mimshel_core::theme::current as theme;
use mimshel_render::Canvas;
use mimshel_text::{Fonts, Style};
use tiny_skia::{
    FillRule, FilterQuality, Paint, PathBuilder, Pattern, Pixmap, SpreadMode, Stroke, Transform,
};

pub type Rect = (f32, f32, f32, f32);

pub struct Card<'a> {
    pub label: &'a str,
    pub thumbnail: Option<&'a Pixmap>,
    pub live: bool,
    pub selected: bool,
    pub hover: bool,
}

pub fn preview(pm: &mut Canvas, rect: Rect, image: Option<&Pixmap>) {
    let (x, y, w, h) = rect;
    let Some(path) = rounded(x, y, w, h, 9.) else {
        return;
    };
    let brush = match image {
        Some(img) => {
            let (iw, ih) = (img.width() as f32, img.height() as f32);
            let k = (w / iw).max(h / ih);
            Paint {
                shader: Pattern::new(
                    img.as_ref(),
                    SpreadMode::Pad,
                    FilterQuality::Bilinear,
                    1.,
                    Transform::from_scale(k, k)
                        .post_translate(x + (w - iw * k) * 0.5, y + (h - ih * k) * 0.5),
                ),
                anti_alias: true,
                ..Paint::default()
            }
        }
        None => paint(theme().hover()),
    };
    pm.fill_path(
        &path,
        &brush,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
    pm.stroke_path(
        &path,
        &paint(theme().line()),
        &Stroke {
            width: 1.,
            ..Default::default()
        },
        Transform::identity(),
        None,
    );
}

impl Card<'_> {
    pub fn draw(&self, pm: &mut Canvas, fonts: &mut Fonts, rect: Rect) {
        let (x, y, w, h) = rect;
        let id = Transform::identity();
        let th = theme();
        preview(pm, rect, self.thumbnail);
        if (self.selected || self.hover)
            && let Some(r) = rounded(x - 3., y - 3., w + 6., h + 6., 12.)
        {
            let ink = if self.selected { th.accent } else { th.muted() };
            pm.stroke_path(
                &r,
                &paint(ink),
                &Stroke {
                    width: if self.selected { 2.6 } else { 1.5 },
                    ..Default::default()
                },
                id,
                None,
            );
        }
        if self.live {
            let (cx, cy) = (x + 15., y + 15.);
            if let Some(b) = circle(cx, cy, 9.5) {
                pm.fill_path(&b, &paint([5, 12, 25, 142]), FillRule::Winding, id, None);
            }
            let mut p = PathBuilder::new();
            p.move_to(cx - 2.5, cy - 4.3);
            p.line_to(cx + 4.4, cy);
            p.line_to(cx - 2.5, cy + 4.3);
            p.close();
            if let Some(shape) = p.finish() {
                pm.fill_path(&shape, &paint([255; 4]), FillRule::Winding, id, None);
            }
        }
        if self.selected {
            let (cx, cy) = (x + w - 15., y + h - 15.);
            if let Some(b) = circle(cx, cy, 9.5) {
                pm.fill_path(&b, &paint(th.accent), FillRule::Winding, id, None);
                pm.stroke_path(
                    &b,
                    &paint([255; 4]),
                    &Stroke {
                        width: 1.4,
                        ..Default::default()
                    },
                    id,
                    None,
                );
            }
            let mut p = PathBuilder::new();
            p.move_to(cx - 4., cy);
            p.line_to(cx - 1., cy + 3.);
            p.line_to(cx + 4.5, cy - 3.);
            if let Some(shape) = p.finish() {
                pm.stroke_path(
                    &shape,
                    &paint([255; 4]),
                    &Stroke {
                        width: 2.,
                        ..Default::default()
                    },
                    id,
                    None,
                );
            }
        }
        let style = Style {
            size: 12.5,
            color: th.text(),
            weight: if self.selected { 600 } else { 400 },
        };
        let width = fonts.measure(self.label, &style).min(w);
        fonts.draw(
            pm,
            self.label,
            &style,
            x + (w - width) * 0.5,
            y + h + 7.,
            Some(w),
        );
    }
}
