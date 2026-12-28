//! Static landscape plus a time-indexed list of small moving lights.
//! The desktop keeps the landscape and repaints only damaged rectangles.
use super::{Rng, Style, dither, glow, rgba, vertical};
use tiny_skia::{FillRule, IntRect, Paint, PathBuilder, Pixmap, Transform};

type Ink = [u8; 4];

fn fill(pm: &mut Pixmap, path: PathBuilder, color: Ink) {
    if let Some(shape) = path.finish() {
        let mut brush = Paint::default();
        brush.set_color(rgba(color));
        pm.fill_path(
            &shape,
            &brush,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

fn disc(pm: &mut Pixmap, x: f32, y: f32, radius: f32, color: Ink) {
    let mut path = PathBuilder::new();
    path.push_circle(x, y, radius);
    fill(pm, path, color);
}

fn pine(path: &mut PathBuilder, x: f32, foot: f32, height: f32, rng: &mut Rng) {
    let top = foot - height;
    path.move_to(x, top);
    let mut left = [(0., 0., 0.); 10];
    for (i, point) in left.iter_mut().enumerate() {
        let frac = (i + 1) as f32 * 0.1;
        let spread = height * (0.025 + frac * 0.14);
        let y = top + height * frac;
        path.line_to(x + spread * (0.65 + rng.next_f32() * 0.5), y);
        path.line_to(x + spread * 0.35, y - height * 0.036);
        *point = (spread * (0.65 + rng.next_f32() * 0.5), spread * 0.35, y);
    }
    path.line_to(x, foot + height * 0.05);
    for &(outer, inner, y) in left.iter().rev() {
        path.line_to(x - inner, y - height * 0.036);
        path.line_to(x - outer, y);
    }
    path.close();
}

fn ridge(pm: &mut Pixmap, rng: &mut Rng, y: f32, amp: f32, phase: f32, trees: f32, ink: Ink) {
    let (w, h) = (pm.width() as f32, pm.height() as f32);
    let mut path = PathBuilder::new();
    let mut forest = PathBuilder::new();
    path.move_to(0.0, h);
    let mut next = 0.0;
    for i in 0..=500 {
        let f = i as f32 / 500.0;
        let x = w * f;
        let rough = (f * 39.0 + phase).sin() * 0.14
            + (f * 93.0 - phase).sin() * 0.06
            + (f * 271.0 + phase).sin() * 0.03
            + rng.next_f32() * 0.045;
        let ground = h
            * (y + amp
                * ((f * 6.1 + phase).sin() * 0.59 + (f * 14.0 - phase).cos() * 0.27 + rough));
        path.line_to(x, ground);
        if trees > 0.0 && x >= next {
            let size = h * trees * (0.24 + 0.76 * rng.next_f32());
            pine(&mut forest, x, ground + h * 0.012, size, rng);
            next += size * 0.16;
        }
    }
    path.line_to(w, h);
    path.close();
    fill(pm, path, ink);
    fill(pm, forest, ink);
}

pub(super) fn landscape(style: Style, width: u32, height: u32) -> Option<Pixmap> {
    let mut pm = Pixmap::new(width, height)?;
    let (w, h) = (width as f32, height as f32);
    let u = w.min(h);
    let mut rng = Rng(0x9fe0_7073);
    let p = &mut pm;
    match style {
        Style::Meteor => {
            vertical(
                p,
                &[
                    (0.0, [9, 13, 48, 255]),
                    (0.29, [44, 47, 122, 255]),
                    (0.55, [92, 132, 205, 255]),
                    (0.70, [255, 175, 160, 255]),
                    (1., [29, 43, 86, 255]),
                ],
            );
            glow(p, 0.64 * w, 0.37 * h, 0.46 * u, [95, 205, 255, 140]);
            for _ in 0..480 {
                let x = w * rng.next_f32();
                let y = h * rng.next_f32() * 0.59;
                let r = u * (0.00024 + 0.00092 * rng.next_f32());
                disc(
                    p,
                    x,
                    y,
                    r,
                    [228, 247, 255, (60. + rng.next_f32() * 182.) as u8],
                );
            }
            glow(p, 0.68 * w, 0.30 * h, 0.16 * u, [184, 239, 255, 180]);
            disc(p, 0.68 * w, 0.30 * h, 0.058 * u, [232, 249, 255, 255]);
            ridge(p, &mut rng, 0.58, 0.18, 2.1, 0., [79, 98, 165, 255]);
            ridge(p, &mut rng, 0.66, 0.16, 4.6, 0., [51, 73, 140, 255]);
            ridge(p, &mut rng, 0.73, 0.17, 0.2, 0.035, [28, 44, 96, 255]);
            ridge(p, &mut rng, 0.85, 0.18, 3.8, 0.108, [12, 21, 56, 255]);
            ridge(p, &mut rng, 1.0, 0.17, 5.4, 0.23, [6, 13, 34, 255]);
        }
        Style::Lagoon => {
            vertical(
                p,
                &[
                    (0., [61, 53, 128, 255]),
                    (0.30, [219, 105, 143, 255]),
                    (0.54, [255, 181, 125, 255]),
                    (0.60, [255, 207, 144, 255]),
                    (0.61, [216, 109, 137, 255]),
                    (1., [49, 40, 103, 255]),
                ],
            );
            glow(p, 0.57 * w, 0.44 * h, 0.47 * u, [255, 170, 76, 184]);
            disc(p, 0.57 * w, 0.445 * h, 0.096 * u, [255, 237, 173, 255]);
            for _ in 0..62 {
                let x = w * rng.next_f32();
                let y = h * (0.20 + rng.next_f32() * 0.32);
                let mut cloud = PathBuilder::new();
                cloud.move_to(x - w * 0.089, y);
                cloud.quad_to(x, y - h * rng.next_f32() * 0.018, x + 0.16 * w, y);
                fill(p, cloud, [255, 206, 171, 45]);
            }
            for (layer, ink) in [
                [191, 95, 119, 255],
                [142, 73, 123, 255],
                [85, 54, 112, 255],
                [49, 39, 86, 255],
            ]
            .into_iter()
            .enumerate()
            {
                let mut path = PathBuilder::new();
                let k = layer as f32;
                let bottom = h * (0.588 + 0.018 * k);
                path.move_to(0., bottom);
                for i in 0..=440 {
                    let f = i as f32 / 440.;
                    let peak = (f - 0.57).abs()
                        * (0.44 + (21. * f + 2.6 * k).sin() * 0.13 + (f * 63. + k).sin() * 0.04);
                    let y = (0.553 + k * 0.049 - peak - rng.next_f32() * 0.006) * h;
                    path.line_to(f * w, y.min(bottom));
                }
                path.line_to(w, bottom);
                fill(p, path, ink);
            }
            for i in 0..650 {
                let f = rng.next_f32();
                let y = (0.603 + 0.40 * f) * h;
                let sun = i < 205;
                let x = if sun {
                    0.57 + (rng.next_f32() - 0.5) * (0.035 + 0.22 * f)
                } else {
                    rng.next_f32()
                };
                let len = (0.001 + rng.next_f32() * 0.071) * (0.4 + f);
                let mut streak = PathBuilder::new();
                streak.move_to((x - len) * w, y);
                streak.line_to(x * w, y - h * 0.0025);
                streak.line_to((x + len) * w, y);
                fill(
                    p,
                    streak,
                    if sun {
                        [255, 214, 129, (154. * (1. - f)) as u8]
                    } else {
                        [255, 182, 156, 62]
                    },
                );
            }
            ridge(p, &mut rng, 1.10, 0.29, 4.8, 0.15, [27, 22, 58, 255]);
        }
        Style::Fireflies => {
            vertical(
                p,
                &[
                    (0., [7, 36, 55, 255]),
                    (0.50, [54, 142, 146, 255]),
                    (0.74, [166, 209, 156, 255]),
                    (1., [9, 63, 69, 255]),
                ],
            );
            glow(p, 0.58 * w, 0.49 * h, 0.67 * u, [229, 247, 168, 173]);
            ridge(p, &mut rng, 0.54, 0.10, 3.6, 0.17, [47, 123, 122, 129]);
            ridge(p, &mut rng, 0.64, 0.11, 0., 0.24, [19, 96, 99, 180]);
            ridge(p, &mut rng, 0.79, 0.11, 4.7, 0.33, [11, 68, 80, 252]);
            for i in 0..12 {
                let mut path = PathBuilder::new();
                let x = 0.25 + 0.056 * i as f32;
                path.move_to(w * x, 0.);
                path.line_to(w * (x + 0.053 * rng.next_f32()), 0.);
                path.line_to(w * (x - 0.29), 0.94 * h);
                path.line_to(w * (x - 0.38), 0.94 * h);
                fill(p, path, [234, 255, 204, 13]);
            }
            ridge(p, &mut rng, 0.87, 0.10, 4.35, 0.20, [6, 45, 58, 255]);
            let mut forest = PathBuilder::new();
            for f in [0.01, 0.13, 0.21, 0.32, 0.86, 0.91, 0.99] {
                pine(
                    &mut forest,
                    f * w,
                    h * 1.12,
                    h * ((f - 0.51_f32).abs() * 1.7 + rng.next_f32() * 0.31),
                    &mut rng,
                );
            }
            fill(p, forest, [4, 29, 44, 255]);
            for _ in 0..52 {
                let x = w * rng.next_f32();
                let y = h * (0.39 + 0.60 * rng.next_f32());
                disc(p, x, y, u * 0.005, [223, 255, 124, 39]);
                disc(p, x, y, u * 0.0016, [246, 255, 171, 149]);
            }
        }
        _ => return None,
    }
    dither(p, &mut rng);
    Some(pm)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    x: f32,
    y: f32,
    radius: f32,
    length: f32,
    slope: f32,
    ink: Ink,
    clip: IntRect,
}

impl Light {
    pub fn bounds(self) -> Option<IntRect> {
        let r = self.radius.ceil() as i32 + 1;
        let dx = self.length.ceil() as i32;
        let dy = (self.slope * self.length).ceil() as i32;
        IntRect::from_ltrb(
            self.x as i32 - r,
            self.y as i32 - r - dy,
            self.x as i32 + r + dx,
            self.y as i32 + r,
        )?
        .intersect(&self.clip)
    }

    pub fn paint(self, pm: &mut Pixmap, origin: (i32, i32)) {
        let (ox, oy) = origin;
        let Some(rect) = self
            .bounds()
            .and_then(|b| b.intersect(&IntRect::from_xywh(ox, oy, pm.width(), pm.height())?))
        else {
            return;
        };
        let stride = pm.width() as usize;
        let buf = pm.data_mut();
        for y in rect.top()..rect.bottom() {
            for x in rect.left()..rect.right() {
                let dx = x as f32 - self.x;
                let along = dx.clamp(0., self.length);
                let dy = y as f32 - self.y + along * self.slope;
                let dist = ((dx - along).powi(2) + dy * dy) / (self.radius * self.radius);
                if dist >= 1. {
                    continue;
                }
                let intensity = (1. - dist).powi(3) * 0.20 + (1. - dist * 19.).max(0.) * 0.80;
                let a =
                    (intensity * (1. - along / (self.length + 1.)) * f32::from(self.ink[3])) as u32;
                let i = ((y - oy) as usize * stride + (x - ox) as usize) * 4;
                for (p, c) in buf[i..i + 3].iter_mut().zip(self.ink) {
                    *p = ((u32::from(*p) * (255 - a) + u32::from(c) * a) / 255) as u8;
                }
            }
        }
    }
}

/// Fixed seeds keep the trajectories independent of frame rate and frame drops.
pub fn lights(style: Style, area: (i32, i32, u32, u32), seconds: f32) -> Vec<Light> {
    let (ox, oy, width, height) = area;
    let Some(clip) = IntRect::from_xywh(ox, oy, width, height) else {
        return vec![];
    };
    let (w, h) = (width as f32, height as f32);
    let u = w.min(h);
    let (count, ink) = match style {
        Style::Meteor => (20, [206, 240, 255]),
        Style::Lagoon => (26, [255, 242, 173]),
        Style::Fireflies => (28, [249, 255, 114]),
        _ => return vec![],
    };
    let mut rng = Rng(0x3040_6fee);
    let mut out = Vec::with_capacity(count + 1);
    for _ in 0..count {
        let (x, y, phase) = (
            rng.next_f32(),
            rng.next_f32(),
            rng.next_f32() * std::f32::consts::TAU,
        );
        let t = seconds * (0.8 + rng.next_f32() * 1.6) + phase;
        let alpha = 0.15 + 0.85 * (t.sin() * 0.5 + 0.5);
        let (x, y, radius, length) = match style {
            Style::Meteor => (x, y * 0.42, 0.003 + alpha * 0.004, 0.),
            Style::Lagoon => (
                0.57 + (x - 0.5) * (0.08 + y * 0.22) + t.sin() * 0.012,
                0.613 + 0.34 * y + (t * 0.5).cos() * 0.005,
                0.0028,
                0.026 * alpha,
            ),
            _ => (
                0.045 + 0.91 * x + (t * 0.32).sin() * 0.038,
                0.28 + 0.65 * y + (t * 0.47).cos() * 0.041,
                0.009 + 0.01 * x,
                0.,
            ),
        };
        out.push(Light {
            x: ox as f32 + w * x,
            y: oy as f32 + h * y,
            radius: (u * radius).max(1.7),
            length: u * length,
            slope: 0.,
            ink: [ink[0], ink[1], ink[2], (alpha * 255.) as u8],
            clip,
        });
    }
    let time = seconds % 4.3;
    if style == Style::Meteor && time < 1.6 {
        let x = 0.34 + ((seconds / 4.3).floor() * 0.38197).fract() * 0.52;
        out.push(Light {
            x: ox as f32 + x * w - time * u * 0.27,
            y: oy as f32 + h * 0.06 + time * u * 0.16,
            radius: (u * 0.0034).max(2.),
            length: 0.115 * u,
            slope: 0.59,
            ink: [
                221,
                250,
                255,
                ((time * std::f32::consts::PI / 1.6).sin() * 255.) as u8,
            ],
            clip,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_damage_matches_a_whole_frame() {
        for style in [Style::Meteor, Style::Lagoon, Style::Fireflies] {
            let area = (100, 20, 480, 300);
            let mut frame = landscape(style, 480, 300).unwrap();
            let poster = frame.clone();
            let lights = lights(style, area, 0.7);
            let mut pixels = 0;
            for l in &lights {
                l.paint(&mut frame, (100, 20));
                let b = l.bounds().unwrap();
                pixels += b.width() * b.height();
            }
            assert!(pixels < 480 * 300 / 12);
            assert_ne!(frame.data(), poster.data());
            for l in &lights {
                let b = l.bounds().unwrap();
                let local = b.translate(-100, -20).unwrap();
                let mut tile = poster.clone_rect(local).unwrap();
                for other in &lights {
                    other.paint(&mut tile, (b.x(), b.y()));
                }
                assert_eq!(frame.clone_rect(local).unwrap().data(), tile.data());
            }
        }
    }
}
