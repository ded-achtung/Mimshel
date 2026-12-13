//! Small, consistent sidebar symbols, including on systems with a sparse icon theme.
use super::*;

const WHITE: [u8; 4] = [255; 4];
pub(super) fn dot(pm: &mut Canvas, x: f32, y: f32, r: f32, c: [u8; 4]) {
    if let Some(shape) = circle(x, y, r) {
        pm.fill_path(
            &shape,
            &paint(c),
            tiny_skia::FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}
pub(super) fn tick(pm: &mut Canvas, x: f32, y: f32) {
    let mut p = PathBuilder::new();
    p.move_to(x - 4.0, y);
    p.line_to(x - 1.0, y + 3.0);
    p.line_to(x + 4.4, y - 3.0);
    line(pm, p, WHITE, 1.9);
}
pub(super) fn lens(pm: &mut Canvas, x: f32, y: f32) {
    let mut p = PathBuilder::new();
    p.push_circle(x - 1.0, y - 1.0, 5.0);
    p.move_to(x + 2.7, y + 2.7);
    p.line_to(x + 6.0, y + 6.0);
    line(pm, p, theme().muted(), 1.7);
}
pub(super) fn external(pm: &mut Canvas, x: f32, y: f32) {
    let mut p = PathBuilder::new();
    p.move_to(x - 4.0, y + 4.0);
    p.line_to(x + 4.0, y - 4.0);
    p.line_to(x - 2.0, y - 4.0);
    p.move_to(x + 4.0, y - 4.0);
    p.line_to(x + 4.0, y + 2.0);
    line(pm, p, theme().muted(), 1.45);
}

pub(super) fn badge(pm: &mut Canvas, id: &str, x: f32, y: f32) {
    let ink = match id {
        "appearance" | "displays" | "network" | "bluetooth" => [53, 123, 226, 255],
        "wallpaper" | "devices" | "power" => [22, 154, 127, 255],
        "dock" | "apps" | "shortcuts" => [128, 92, 208, 255],
        "health" | "sound" => [216, 76, 108, 255],
        "lock" | "startup" => [214, 129, 30, 255],
        "terminal" => [61, 73, 92, 255],
        _ => [98, 122, 155, 255],
    };
    fill(pm, (x, y, 22.0, 22.0), ink, 6.0);
    outline(pm, (x, y, 22.0, 22.0), [255, 255, 255, 40], 6.0, 1.0);
    let path = |pm: &mut Canvas, points: &[(f32, f32)]| {
        let mut p = PathBuilder::new();
        p.move_to(x + points[0].0, y + points[0].1);
        for &(a, b) in &points[1..] {
            p.line_to(x + a, y + b)
        }
        line(pm, p, WHITE, 1.5);
    };
    let frame =
        |pm: &mut Canvas, dx, dy, w, h, r| outline(pm, (x + dx, y + dy, w, h), WHITE, r, 1.4);
    let block = |pm: &mut Canvas, dx, dy, w, h, r| fill(pm, (x + dx, y + dy, w, h), WHITE, r);
    match id {
        "appearance" => {
            frame(pm, 4.0, 4.0, 14.0, 14.0, 7.0);
            let mut s = PathBuilder::new();
            s.move_to(x + 11., y + 4.5);
            s.cubic_to(x + 2.5, y + 4.5, x + 2.5, y + 17.5, x + 11., y + 17.5);
            s.close();
            pm.fill_path(
                &s.finish().unwrap(),
                &paint(WHITE),
                tiny_skia::FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
        "wallpaper" => {
            dot(pm, x + 14.8, y + 7., 1.9, WHITE);
            path(
                pm,
                &[
                    (4., 15.),
                    (9., 8.),
                    (13., 13.),
                    (15., 11.),
                    (18., 15.),
                    (4., 15.),
                ],
            );
        }
        "menubar" => {
            frame(pm, 3.5, 5., 15., 12., 2.);
            block(pm, 4., 6., 14., 2.8, 0.8);
        }
        "dock" => {
            frame(pm, 3., 10., 16., 7., 2.3);
            for i in [6., 10., 14.] {
                block(pm, i, 6., 2., 3., 1.);
            }
        }
        "lock" => {
            frame(pm, 6.8, 4., 8.4, 10., 4.);
            block(pm, 4.8, 9., 12.4, 9., 2.);
            dot(pm, x + 11., y + 13.5, 1.3, ink);
        }
        "apps" | "parts" => {
            for dx in [4.5, 12.] {
                for dy in [4.5, 12.] {
                    if id == "apps" {
                        block(pm, dx, dy, 5.5, 5.5, 1.4)
                    } else {
                        frame(pm, dx, dy, 5.5, 5.5, 1.4)
                    }
                }
            }
        }
        "terminal" => {
            path(pm, &[(5.5, 6.5), (10., 11.), (5.5, 15.5)]);
            path(pm, &[(11., 15.5), (16., 15.5)]);
        }
        "health" => path(
            pm,
            &[
                (3.5, 11.),
                (7., 11.),
                (9., 5.),
                (12., 17.),
                (14.5, 10.),
                (18.5, 10.),
            ],
        ),
        "devices" | "power" => {
            frame(pm, 3.5, 6.5, 14., 9., 2.);
            block(pm, 18.5, 9., 1.5, 4., 0.7);
            block(pm, 6., 9., 7., 4., 0.8);
        }
        "displays" => {
            frame(pm, 3., 4.5, 16., 11., 2.);
            block(pm, 10., 15., 2., 2., 0.);
            block(pm, 7., 17., 8., 1.5, 0.7);
        }
        "keyboard" | "shortcuts" => {
            frame(pm, 2.5, 5., 17., 12., 2.);
            for dy in [7.6, 10.5] {
                for dx in [6., 9.2, 12.4, 15.6] {
                    dot(pm, x + dx, y + dy + 0.5, 0.9, WHITE);
                }
            }
            block(pm, 7., 13.4, 8., 1.3, 0.6);
        }
        "trackpad" => {
            frame(pm, 2.8, 4.8, 16.4, 12.4, 2.4);
            for (dx, dy) in [(7., 10.4), (11., 9.1), (15., 10.4)] {
                block(pm, dx - 1., dy - 1.6, 2., 4., 1.);
            }
        }
        "mouse" => {
            frame(pm, 5.7, 3., 10.6, 16., 5.);
            block(pm, 10.25, 6., 1.5, 4., 0.7);
        }
        "network" => {
            for r in [5., 9.] {
                let mut p = PathBuilder::new();
                p.move_to(x + 11. - r * 0.8, y + 15. - r * 0.6);
                p.quad_to(
                    x + 11.,
                    y + 15. - r * 1.35,
                    x + 11. + r * 0.8,
                    y + 15. - r * 0.6,
                );
                line(pm, p, WHITE, 1.7);
            }
            dot(pm, x + 11., y + 15., 1.6, WHITE);
        }
        "bluetooth" => path(
            pm,
            &[
                (6.5, 7.),
                (15.5, 15.),
                (11., 18.5),
                (11., 3.5),
                (15.5, 7.),
                (6.5, 15.),
            ],
        ),
        "sound" => {
            path(
                pm,
                &[
                    (5., 9.),
                    (8., 9.),
                    (11., 6.),
                    (11., 16.),
                    (8., 13.),
                    (5., 13.),
                    (5., 9.),
                ],
            );
            let mut p = PathBuilder::new();
            p.move_to(x + 14., y + 7.);
            p.quad_to(x + 20., y + 11., x + 14., y + 15.);
            line(pm, p, WHITE, 1.6);
        }
        "startup" => path(pm, &[(7., 5.), (17., 11.), (7., 17.), (7., 5.)]),
        _ => {
            for (dy, dx) in [(7., 9.), (11., 14.), (15., 8.)] {
                block(pm, 4., dy, 14., 1.2, 0.6);
                dot(pm, x + dx, y + dy + 0.5, 1.9, WHITE);
            }
        }
    }
}
