//! Direct choices on the appearance page. Both the samples and the shell
//! use the same accent palette. Paint the samples in points at the current DPI.
use super::*;
use mimshel_core::theme::{accent_color, alpha, mix};
use tiny_skia::{GradientStop, LinearGradient, Point, SpreadMode};

pub(super) fn card() -> [u8; 4] {
    if theme().light {
        [255; 4]
    } else {
        [42, 45, 52, 255]
    }
}

fn sample(pm: &mut Canvas, (x, y, w, h): Rect, light: bool) {
    let (a, b, far, near) = if light {
        (
            [109, 176, 248, 255],
            [255, 215, 167, 255],
            [130, 145, 221, 255],
            [76, 100, 193, 255],
        )
    } else {
        (
            [31, 40, 107, 255],
            [159, 110, 211, 255],
            [74, 68, 164, 255],
            [41, 45, 119, 255],
        )
    };
    let mut sky = paint(a);
    if let Some(gradient) = LinearGradient::new(
        Point::from_xy(x, y),
        Point::from_xy(x + w * 0.17, y + h * 1.25),
        vec![
            GradientStop::new(0., color(a)),
            GradientStop::new(1., color(b)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        sky.shader = gradient;
    }
    if let Some(r) = rounded(x, y, w, h, 7.0) {
        pm.fill_path(
            &r,
            &sky,
            tiny_skia::FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
    let sun = (x + w * 0.82, y + h * 0.32);
    symbols::dot(pm, sun.0, sun.1, 10., [255, 237, 196, 255]);
    if !light {
        symbols::dot(pm, sun.0 + 4., sun.1 - 3., 8., [91, 75, 166, 255]);
        for (u, v) in [
            (0.08, 0.2),
            (0.91, 0.25),
            (0.72, 0.12),
            (0.15, 0.37),
            (0.95, 0.46),
        ] {
            symbols::dot(pm, x + w * u, y + h * v, 1.0, [255, 255, 255, 200]);
        }
    }
    for (c, left, top, mid, right) in [
        (far, 0.62, 0.15, 1.00, 0.47),
        (near, 0.80, 0.48, 1.05, 0.68),
    ] {
        let mut p = PathBuilder::new();
        p.move_to(x, y + h * left);
        p.cubic_to(
            x + w * 0.27,
            y + h * top,
            x + w * 0.56,
            y + h * mid,
            x + w,
            y + h * right,
        );
        p.line_to(x + w, y + h - 7.);
        p.quad_to(x + w, y + h, x + w - 7., y + h);
        p.line_to(x + 7., y + h);
        p.quad_to(x, y + h, x, y + h - 7.);
        p.close();
        if let Some(s) = p.finish() {
            pm.fill_path(
                &s,
                &paint(c),
                tiny_skia::FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    }
    // Miniature file window with a sidebar, a title and selected item.
    let sw = (w * 0.53).round().min(160.);
    let sh = (h * 0.68).round();
    let sx = (x + (w - sw) / 2.).round();
    let sy = (y + h * 0.1).round();
    let panel = if light {
        [253, 254, 255, 255]
    } else {
        [35, 38, 47, 255]
    };
    let ink = if light {
        [48, 65, 88, 255]
    } else {
        [221, 226, 240, 255]
    };
    fill(pm, (sx - 2., sy + 2., sw + 4., sh + 2.), [0, 0, 20, 45], 6.);
    fill(pm, (sx, sy, sw, sh), panel, 5.);
    let side = (sw * 0.32).round();
    fill(pm, (sx, sy, side, sh), mix(panel, ink, 10), 5.);
    fill(pm, (sx + side - 6., sy, 6., sh), mix(panel, ink, 10), 0.);
    for (i, c) in [
        [245, 98, 105, 255],
        [248, 189, 76, 255],
        [57, 192, 132, 255],
    ]
    .into_iter()
    .enumerate()
    {
        symbols::dot(pm, sx + 6. + i as f32 * 6., sy + 6., 1.9, c);
    }
    for i in 0..3 {
        let row = sy + 14. + i as f32 * 9.;
        if i == 0 {
            fill(pm, (sx + 3., row - 2., side - 6., 7.), theme().accent, 2.)
        }
        fill(
            pm,
            (sx + 6., row, side - 13., 2.5),
            if i == 0 {
                [255, 255, 255, 214]
            } else {
                alpha(ink, 114)
            },
            1.,
        );
    }
    let dx = sx + side + 6.;
    fill(pm, (dx, sy + 7., sw * 0.31, 4.), ink, 2.);
    for i in 0..2 {
        let py = sy + 15. + i as f32 * 14.;
        fill(pm, (dx, py, sw - side - 12., 11.), mix(panel, ink, 9), 2.5);
        fill(pm, (dx + 4., py + 4., sw * 0.22, 3.), alpha(ink, 118), 1.);
        let tx = sx + sw - 24.;
        fill(
            pm,
            (tx, py + 2., 14., 7.),
            if i == 0 {
                theme().accent
            } else {
                alpha(ink, 90)
            },
            3.5,
        );
        symbols::dot(
            pm,
            tx + if i == 0 { 10.5 } else { 3.5 },
            py + 5.5,
            2.4,
            [255; 4],
        );
    }
    let dock = x + w / 2. - 28.;
    fill(pm, (dock, y + h - 12., 56., 10.), alpha(panel, 190), 4.);
    for (i, c) in [
        theme().accent,
        [39, 179, 156, 255],
        [255, 144, 82, 255],
        [153, 110, 236, 255],
        [250, 92, 134, 255],
    ]
    .into_iter()
    .enumerate()
    {
        fill(
            pm,
            (dock + 5. + 10. * i as f32, y + h - 10., 6., 6.),
            c,
            1.8,
        );
    }
}

impl SettingsView {
    pub(super) fn samples(
        &mut self,
        pm: &mut Canvas,
        fonts: &mut Fonts,
        index: usize,
        y: f32,
        row: &Row,
    ) {
        let Control::Choice(options) = &row.control else {
            return;
        };
        let w = pm.width() as f32 - 2. * PAD;
        let width = ((w - 14.) / 2.).floor();
        let height = row_height(row);
        for (i, (value, label)) in options.iter().take(2).enumerate() {
            let hit = Hit::Inline(index, i);
            let selected = self.value(&row.key) == value;
            let x = PAD + (w - width) * i as f32;
            let r = (x, y, width, height);
            let tint = if selected {
                theme().selected()
            } else if self.hover == Some(hit) {
                theme().toolbar()
            } else {
                card()
            };
            fill(pm, r, tint, 12.);
            sample(
                pm,
                (x + 6., y + 6., width - 12., height - 39.),
                value == "light",
            );
            let edge = if selected {
                theme().accent
            } else if self.hover == Some(hit) {
                theme().link()
            } else {
                theme().line()
            };
            outline(pm, r, edge, 11., if selected { 2. } else { 1. });
            let cy = y + height - 16.5;
            let style = if selected {
                text_sel_style()
            } else {
                text_style()
            };
            self.texts.draw(
                fonts,
                pm,
                label,
                &style,
                x + 14.,
                cy - style.line_height() / 2.,
                Some(width - 56.),
            );
            let cx = x + width - 20.;
            if selected {
                symbols::dot(pm, cx, cy, 8.5, theme().accent);
                symbols::tick(pm, cx, cy);
            } else {
                outline(pm, (cx - 7., cy - 7., 14., 14.), theme().off(), 7., 1.4);
            }
            self.hits.push(((x + SIDEBAR_W, y, width, height), hit));
        }
    }

    pub(super) fn palette(
        &mut self,
        pm: &mut Canvas,
        fonts: &mut Fonts,
        index: usize,
        cy: f32,
        row: &Row,
    ) {
        let Control::Choice(options) = &row.control else {
            return;
        };
        let right = pm.width() as f32 - PAD - 12.;
        let left = right - 34. * options.len() as f32;
        for (i, (value, label)) in options.iter().enumerate() {
            let hit = Hit::Inline(index, i);
            let selected = self.value(&row.key) == value;
            let cx = left + i as f32 * 34. + 17.;
            let c = accent_color(value);
            symbols::dot(pm, cx, cy, 11., c);
            if selected || self.hover == Some(hit) {
                outline(
                    pm,
                    (cx - 14., cy - 14., 28., 28.),
                    if selected { c } else { theme().off() },
                    14.,
                    1.6,
                );
            }
            if selected {
                symbols::tick(pm, cx, cy);
                let width = self.texts.measure(fonts, label, &value_style());
                if left - width > PAD + 152. {
                    self.texts.draw(
                        fonts,
                        pm,
                        label,
                        &value_style(),
                        left - width - 10.,
                        cy - value_style().line_height() / 2.,
                        None,
                    );
                }
            }
            self.hits
                .push(((SIDEBAR_W + cx - 16., cy - 16., 32., 32.), hit));
        }
    }

    pub(super) fn density_control(
        &mut self,
        pm: &mut Canvas,
        fonts: &mut Fonts,
        index: usize,
        cy: f32,
        row: &Row,
    ) {
        let Control::Choice(options) = &row.control else {
            return;
        };
        let bw = ((pm.width() as f32 - 2. * PAD - 182.) / 2.)
            .clamp(83., 112.)
            .floor();
        let left = pm.width() as f32 - PAD - 14. - 2. * bw;
        fill(pm, (left, cy - 15., 2. * bw, 30.), theme().bg(), 8.);
        outline(pm, (left, cy - 15., 2. * bw, 30.), theme().line(), 8., 1.);
        for (i, (value, label)) in options.iter().enumerate() {
            let hit = Hit::Inline(index, i);
            let x = left + i as f32 * bw;
            let selected = self.value(&row.key) == value;
            if selected || self.hover == Some(hit) {
                fill(
                    pm,
                    (x + 2., cy - 13., bw - 4., 26.),
                    if selected {
                        theme().selected()
                    } else {
                        theme().hover()
                    },
                    6.,
                );
            }
            let style = style(
                12.5,
                if selected {
                    theme().link()
                } else {
                    theme().muted()
                },
                if selected { 650 } else { 450 },
            );
            let width = self.texts.measure(fonts, label, &style).min(bw - 10.);
            self.texts.draw(
                fonts,
                pm,
                label,
                &style,
                x + (bw - width) / 2.,
                cy - style.line_height() / 2.,
                Some(bw - 10.),
            );
            self.hits.push(((SIDEBAR_W + x, cy - 15., bw, 30.), hit));
        }
    }
}
