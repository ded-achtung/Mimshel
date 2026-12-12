//! Small vector illustrations drawn at the window's current scale.
use super::*;
use mimshel_core::theme::Rgba;
use tiny_skia::{GradientStop, LinearGradient, Point, SpreadMode};

const WHITE: Rgba = [255; 4];
const GREEN: Rgba = [34, 178, 101, 255];
const AMBER: Rgba = [230, 131, 25, 255];

fn wash(pm: &mut Canvas, shape: Option<tiny_skia::Path>, bounds: Rect, a: Rgba, b: Rgba) {
    let (x, y, w, h) = bounds;
    let mut ink = paint(a);
    if let Some(shader) = LinearGradient::new(
        Point::from_xy(x, y),
        Point::from_xy(x + w, y + h),
        vec![
            GradientStop::new(0., color(a)),
            GradientStop::new(1., color(b)),
        ],
        SpreadMode::Pad,
        Transform::identity(),
    ) {
        ink.shader = shader;
    }
    if let Some(shape) = shape {
        pm.fill_path(
            &shape,
            &ink,
            tiny_skia::FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

pub(super) fn clock(pm: &mut Canvas, x: f32, y: f32) {
    let ink = theme().muted();
    outline(pm, (x - 6., y - 6., 12., 12.), ink, 6., 1.25);
    let mut p = PathBuilder::new();
    p.move_to(x, y - 3.4);
    p.line_to(x, y);
    p.line_to(x + 2.5, y + 1.3);
    line(pm, p, ink, 1.3);
}

pub(super) fn refresh(pm: &mut Canvas, x: f32, y: f32, ink: Rgba) {
    let mut p = PathBuilder::new();
    p.move_to(x + 4.7, y - 3.);
    p.cubic_to(x + 0.6, y - 9., x - 6., y - 5.2, x - 6., y);
    p.cubic_to(x - 6., y + 7.3, x + 4., y + 8.2, x + 5.3, y + 1.5);
    p.move_to(x + 4.8, y - 6.8);
    p.line_to(x + 4.8, y - 2.5);
    p.line_to(x + 0.6, y - 2.5);
    line(pm, p, ink, 1.65);
}

pub(super) fn chevron(pm: &mut Canvas, x: f32, y: f32, open: bool) {
    let mut p = PathBuilder::new();
    if open {
        p.move_to(x - 4., y - 2.);
        p.line_to(x, y + 2.);
        p.line_to(x + 4., y - 2.);
    } else {
        p.move_to(x - 2., y - 4.);
        p.line_to(x + 2., y);
        p.line_to(x - 2., y + 4.);
    }
    line(pm, p, theme().muted(), 1.7);
}

pub(super) fn mark(pm: &mut Canvas, x: f32, y: f32, r: f32, good: bool) {
    symbols::dot(pm, x, y, r, if good { GREEN } else { AMBER });
    let mut p = PathBuilder::new();
    if good {
        p.move_to(x - r * 0.47, y);
        p.line_to(x - r * 0.14, y + r * 0.33);
        p.line_to(x + r * 0.49, y - r * 0.34);
    } else {
        p.move_to(x, y - r * 0.49);
        p.line_to(x, y + r * 0.07);
        symbols::dot(pm, x, y + r * 0.46, 0.13 * r, WHITE);
    }
    line(pm, p, WHITE, (r * 0.21).max(1.45));
}

/// A silver laptop, curved wallpaper, pulse trace and a detachable status badge.
pub(super) fn computer(pm: &mut Canvas, cx: f32, cy: f32, width: f32, result: Option<bool>) {
    let w = width;
    let h = (w * 0.64).round();
    let x = cx - w / 2.;
    let y = cy - h / 2. - 2.;
    let b = y + h;
    let r = x + w;
    let edge = [115, 124, 142, 255];
    let silver = [232, 236, 243, 255];
    let black = [20, 23, 33, 255];
    for i in 1..=4 {
        let d = i as f32 * 1.6;
        fill(
            pm,
            (x - 8. - d, b + 3., w + 16. + 2. * d, 1. + d),
            [4, 9, 22, 14],
            d,
        );
    }
    wash(
        pm,
        rounded(x - 1., y - 1., w + 2., h + 3., 7.),
        (x, y, w, h),
        silver,
        edge,
    );
    fill(pm, (x, y, w, h + 2.), black, 6.);
    let screen = (x + 3., y + 3., w - 6., h - 6.);
    let (sx, sy, sw, sh) = screen;
    wash(
        pm,
        rounded(sx, sy, sw, sh, 3.),
        screen,
        [27, 38, 148, 255],
        [95, 188, 250, 255],
    );
    for (v, u, t, z, a, end) in [
        (
            0.32,
            1.1,
            -0.24,
            0.19,
            [134, 101, 255, 255],
            [87, 210, 253, 255],
        ),
        (
            0.51,
            0.08,
            1.06,
            0.40,
            [56, 76, 222, 255],
            [32, 132, 229, 255],
        ),
        (
            0.89,
            1.06,
            0.28,
            0.56,
            [28, 37, 118, 255],
            [44, 75, 186, 255],
        ),
    ] {
        let mut p = PathBuilder::new();
        p.move_to(sx, sy + v * sh);
        p.cubic_to(
            sx + sw * 0.37,
            sy + u * sh,
            sx + sw * 0.64,
            sy + t * sh,
            sx + sw,
            sy + z * sh,
        );
        p.line_to(sx + sw, sy + sh);
        p.line_to(sx, sy + sh);
        p.close();
        wash(pm, p.finish(), screen, a, end);
    }
    let mut pulse = PathBuilder::new();
    pulse.move_to(cx - 0.29 * w, cy);
    for (u, v) in [
        (-0.15, 0.),
        (-0.1, -0.09),
        (-0.05, 0.12),
        (0.019, -0.25),
        (0.08, 0.18),
        (0.135, 0.),
        (0.27, 0.),
    ] {
        pulse.line_to(cx + u * w, cy + v * h);
    }
    line(pm, pulse, WHITE, 2.3);
    symbols::dot(pm, cx, y + 1.55, 0.8, edge);
    wash(
        pm,
        rounded(x - 10., b - 1., w + 20., 6., 3.),
        (x, b - 1., 0., 6.),
        silver,
        edge,
    );
    fill(pm, (cx - 11., b - 1., 22., 2.2), edge, 1.1);
    let (ax, ay) = (r - 3., b - 6.);
    symbols::dot(pm, ax, ay + 1.5, 18., [0, 0, 20, 55]);
    symbols::dot(pm, ax, ay, 17.5, appearance::card());
    if let Some(good) = result {
        mark(pm, ax, ay, 15., good);
    } else {
        symbols::dot(pm, ax, ay, 15., theme().accent);
        refresh(pm, ax, ay, WHITE);
    }
}
