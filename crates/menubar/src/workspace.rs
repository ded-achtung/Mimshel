//! Workspace buttons use the same rectangles for drawing and hit testing.
use super::{Bar, ITEM_PAD, Part, TEXT, paint, rounded};
use mimshel_core::{i18n::t, theme};
use mimshel_render::Canvas;
use mimshel_text::{Fonts, Style};
use tiny_skia::{FillRule, Transform};

const BUTTON: f32 = 27.0;
const GAP: f32 = 8.0;
const MAX_BUTTONS: u32 = 8;
const LABEL: Style = Style {
    size: 12.0,
    weight: 500,
    ..TEXT
};
const NUMBER: Style = Style {
    size: 13.0,
    weight: 600,
    ..TEXT
};

impl Bar {
    /// Prefer the middle of the display. If menu titles need the space,
    /// keep the current number visible in a compact readout.
    pub(super) fn place_workspaces(
        &self,
        fonts: &mut Fonts,
        parts: &mut Vec<(Part, f32, f32)>,
        left: f32,
        right: f32,
    ) -> f32 {
        let Some((current, count)) = self.workspaces else {
            return right;
        };
        if count <= 1 || current >= count {
            return right;
        }
        let center = |width: f32| ((self.width as f32 - width) / 2.0).round();
        let limit = right - GAP;
        if count <= MAX_BUTTONS {
            let label = fonts
                .measure(t(self.language, "menubar.workspace"), &LABEL)
                .ceil()
                + 16.0;
            let width = label + count as f32 * BUTTON;
            if left + GAP <= limit - width {
                let x = center(width).clamp(left + GAP, limit - width);
                parts.push((Part::WorkspaceLabel, x, label));
                for i in 0..count {
                    parts.push((Part::Workspace(i), x + label + i as f32 * BUTTON, BUTTON));
                }
                return x;
            }
        }
        let text = summary(current, count);
        let width = fonts.measure(&text, &NUMBER).ceil() + 16.0;
        let x_max = limit - width;
        let mut start = 0.0;
        for (part, x, w) in parts.iter_mut() {
            if *part == Part::Apple {
                start = *x + *w;
            }
            if *part == Part::App {
                let room = x_max - GAP - *x;
                if room < 2.0 * ITEM_PAD + 12.0 {
                    return right;
                }
                *w = w.min(room);
                start = *x + *w;
            }
        }
        if start + GAP > x_max {
            return right;
        }
        let x = center(width).max(left + GAP).min(x_max);
        parts.push((Part::WorkspaceSummary, x, width));
        x
    }

    pub(super) fn draw_workspace(
        &self,
        pm: &mut Canvas,
        fonts: &mut Fonts,
        part: Part,
        x: f32,
        width: f32,
    ) {
        let Some((current, count)) = self.workspaces else {
            return;
        };
        let h = self.height as f32;
        let cy = h / 2.0;
        let track = (h - 3.0).clamp(14.0, 24.0);
        let mut pill = |x: f32, w: f32, height: f32, color| {
            if let Some(path) = rounded(x, cy - height / 2.0, w, height, 7.0) {
                pm.fill_path(
                    &path,
                    &paint(color),
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        };
        let accent = theme::current().accent;
        let (text, style) = match part {
            Part::WorkspaceLabel => {
                pill(x, width + count as f32 * BUTTON, track, [9, 14, 24, 155]);
                (t(self.language, "menubar.workspace").to_owned(), LABEL)
            }
            Part::Workspace(i) => {
                let mut style = NUMBER;
                if i == current {
                    pill(x + 2.0, width - 4.0, track - 4.0, accent);
                    style.weight = 800;
                    style.color = [255; 4];
                }
                ((i + 1).to_string(), style)
            }
            Part::WorkspaceSummary => {
                pill(x, width, track - 2.0, accent);
                (summary(current, count), NUMBER)
            }
            _ => return,
        };
        let tx = (x + (width - fonts.measure(&text, &style)) / 2.0).round();
        let ty = ((h - style.line_height()) / 2.0).round();
        fonts.draw(pm, &text, &style, tx, ty, None);
    }
}

fn summary(current: u32, count: u32) -> String {
    format!("{} / {count}", current + 1)
}
