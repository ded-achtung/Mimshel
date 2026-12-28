//! The panel, option rows and hit targets share the same logical coordinates.
//! Only the controls are scaled. The background and the crop stay at 1:1.
use super::{
    Destination, Mode, Preferences,
    area::{Point, Rect},
};
use mimshel_core::i18n::Language;
use mimshel_text::{Fonts, Style};
use mimshel_widgets::shape::{circle, paint, rounded};
use tiny_skia::{FillRule, LineCap, LineJoin, Path, PathBuilder, Pixmap, Stroke, Transform};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Close,
    Mode(Mode),
    Options,
    Take,
    Save(Destination),
    Timer(u8),
    Preview,
    AutoCopy,
    Panel,
    Outside,
}
use Action::{Close, Options, Outside, Panel, Preview, Save, Take, Timer};

const BAR: [(Action, i32, i32); 6] = [
    (Close, 6, 40),
    (Action::Mode(Mode::Screen), 60, 48),
    (Action::Mode(Mode::Window), 112, 48),
    (Action::Mode(Mode::Area), 164, 48),
    (Options, 234, 138),
    (Take, 382, 110),
];
const WIDTH: i32 = 502;
const HEIGHT: i32 = 62;
const MENU_W: i32 = 240;
const MENU_H: i32 = 336;
const ROWS: [(Action, i32, &str); 8] = [
    (Save(Destination::Pictures), 34, "shot.folder"),
    (Save(Destination::Desktop), 66, "desktop.error_title"),
    (Save(Destination::Clipboard), 98, "shot.clipboard"),
    (Timer(0), 168, "shot.now"),
    (Timer(5), 200, "shot.five"),
    (Timer(10), 232, "shot.ten"),
    (Preview, 266, "shot.preview"),
    (Action::AutoCopy, 298, "shot.auto_copy"),
];

#[derive(Clone, Copy)]
pub struct Layout {
    pub scale: f32,
    pub monitor: Rect,
    bar: Rect,
    menu: Rect,
}
impl Layout {
    pub fn new(monitor: Rect, scale: f32) -> Self {
        let scale = scale
            .clamp(1.0, 3.0)
            .min(monitor.w as f32 / (WIDTH + 18) as f32)
            .min(monitor.h as f32 / (MENU_H + HEIGHT + 36) as f32);
        let px = |n: i32| (n as f32 * scale).round() as i32;
        let margin = px(98).min((monitor.h - px(HEIGHT + MENU_H + 23)).max(4));
        let bar = Rect::new(
            monitor.x + (monitor.w - px(WIDTH)) / 2,
            monitor.bottom() - margin - px(HEIGHT),
            px(WIDTH),
            px(HEIGHT),
        );
        let menu = Rect::new(
            bar.x + px(303 - MENU_W / 2),
            bar.y - px(MENU_H + 9),
            px(MENU_W),
            px(MENU_H),
        );
        Self {
            scale,
            monitor,
            bar,
            menu,
        }
    }

    /// Leave room for the bottom handles and dimensions whenever possible.
    /// For a region along the bottom edge, open the panel above it instead.
    pub fn placed(mut self, prefs: &Preferences) -> Self {
        let Some(area) = prefs.area.filter(|_| prefs.mode == Mode::Area) else {
            return self;
        };
        let px = |n: f32| (n * self.scale).round() as i32;
        if area.right() < self.bar.x
            || area.x > self.bar.right()
            || area.bottom() + px(48.) <= self.bar.y
        {
            return self;
        }
        let below = area.bottom() + px(48.);
        let above = self.monitor.y + px(48.);
        if below + self.bar.h + px(12.) <= self.monitor.bottom() {
            self.bar.y = below;
            self.menu.y = below - self.menu.h - px(9.);
        } else if above + self.bar.h + px(48.) <= area.y
            && above + self.bar.h + self.menu.h + px(12.) <= self.monitor.bottom()
        {
            self.bar.y = above;
            self.menu.y = self.bar.bottom() + px(9.);
        }
        self
    }

    pub fn hit(&self, p: Point, options: bool) -> Action {
        if options && self.menu.contains(p) {
            let y = self.logical(p.1 - self.menu.y);
            return ROWS
                .iter()
                .find(|(_, top, _)| (*top..*top + 32).contains(&y))
                .map_or(Panel, |row| row.0);
        }
        if self.bar.contains(p) {
            let x = self.logical(p.0 - self.bar.x);
            return BAR
                .iter()
                .find(|(_, left, w)| (*left..*left + *w).contains(&x))
                .map_or(Panel, |entry| entry.0);
        }
        Outside
    }

    pub fn logical(&self, n: i32) -> i32 {
        (n as f32 / self.scale) as i32
    }
}

type Color = [u8; 4];
const WHITE: Color = [255, 255, 255, 255];
const SOFT: Color = [218, 222, 232, 255];
const BLUE: Color = [24, 126, 255, 255];
const LIGHT: Color = [110, 185, 255, 255];
const GLASS: Color = [33, 36, 45, 239];
const HOVER: Color = [255, 255, 255, 24];
const LINE: Color = [255, 255, 255, 44];

pub struct Brush<'a> {
    pub fonts: &'a mut Fonts,
    pub lang: Language,
    pub k: f32,
}

struct Canvas<'a> {
    pix: &'a mut Pixmap,
    fonts: &'a mut Fonts,
    transform: Transform,
    k: f32,
    lang: Language,
}

impl<'a> Canvas<'a> {
    fn new(pix: &'a mut Pixmap, b: &'a mut Brush<'_>, x: i32, y: i32) -> Self {
        Self {
            pix,
            fonts: b.fonts,
            transform: Transform::from_row(b.k, 0., 0., b.k, x as f32, y as f32),
            k: b.k,
            lang: b.lang,
        }
    }

    fn fill(&mut self, path: Option<Path>, color: Color) {
        if let Some(path) = path {
            self.pix.fill_path(
                &path,
                &paint(color),
                FillRule::Winding,
                self.transform,
                None,
            );
        }
    }

    fn outline(&mut self, path: Option<Path>, color: Color, width: f32) {
        let stroke = Stroke {
            width,
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Stroke::default()
        };
        if let Some(path) = path {
            self.pix
                .stroke_path(&path, &paint(color), &stroke, self.transform, None);
        }
    }

    fn line(&mut self, pts: &[(f32, f32)], color: Color, width: f32) {
        let mut path = PathBuilder::new();
        path.move_to(pts[0].0, pts[0].1);
        for &(x, y) in &pts[1..] {
            path.line_to(x, y);
        }
        self.outline(path.finish(), color, width);
    }

    fn label(&mut self, text: &str, center: (f32, f32), size: f32, weight: u16, color: Color) {
        let style = Style {
            size: size * self.k,
            weight,
            color,
        };
        let w = self.fonts.measure(text, &style);
        let x = self.transform.tx + center.0 * self.k - w / 2.;
        let y = self.transform.ty + center.1 * self.k - style.line_height() / 2.;
        self.fonts
            .draw_pixels(self.pix, text, &style, x.round(), y.round(), None);
    }

    fn row(&mut self, key: &str, y: f32, title: bool) {
        let style = Style {
            size: if title { 12. } else { 14. } * self.k,
            weight: if title { 650 } else { 500 },
            color: if title { SOFT } else { WHITE },
        };
        let x = self.transform.tx + if title { 17. } else { 37. } * self.k;
        let y = self.transform.ty + y * self.k - style.line_height() / 2.;
        self.fonts.draw_pixels(
            self.pix,
            self.lang.text(key),
            &style,
            x.round(),
            y.round(),
            Some(196. * self.k),
        );
    }

    fn sheet(&mut self, w: f32, h: f32, r: f32) {
        for i in [13., 9., 6., 4., 2., 1.] {
            self.fill(
                rounded(-i, i * -0.55, w + 2. * i, h + 2. * i, r + i),
                [0, 0, 0, 12],
            );
        }
        self.fill(rounded(0., 0., w, h, r), GLASS);
        self.outline(
            rounded(0.5, 0.5, w - 1., h - 1., r - 0.5),
            [255, 255, 255, 72],
            1.,
        );
    }

    fn close(&mut self, x: f32, y: f32, hot: bool) {
        self.fill(
            circle(x, y, 10.),
            [255, 255, 255, if hot { 75 } else { 34 }],
        );
        self.line(&[(x - 3.5, y - 3.5), (x + 3.5, y + 3.5)], WHITE, 1.65);
        self.line(&[(x + 3.5, y - 3.5), (x - 3.5, y + 3.5)], WHITE, 1.65);
    }

    fn icon(&mut self, mode: Mode, c: f32, y: f32, col: Color) {
        match mode {
            Mode::Screen => {
                self.outline(rounded(c - 12., y - 10., 24., 16.5, 2.4), col, 1.8);
                self.line(&[(c, y + 7.), (c, y + 10.)], col, 1.8);
                self.line(&[(c - 5., y + 10.), (c + 5., y + 10.)], col, 1.8);
            }
            Mode::Window => {
                self.outline(rounded(c - 11., y - 9., 22., 18., 2.8), col, 1.8);
                self.line(&[(c - 10., y - 3.), (c + 10., y - 3.)], col, 1.6);
                for dx in [-7.5, -4.5, -1.5] {
                    self.fill(circle(c + dx, y - 6., 0.94), col);
                }
            }
            Mode::Area => {
                for (dx, dy) in [(-1., -1.), (1., -1.), (-1., 1.), (1., 1.)] {
                    self.line(
                        &[
                            (c + dx * 7., y + dy * 9.),
                            (c + dx * 11., y + dy * 9.),
                            (c + dx * 11., y + dy * 5.),
                        ],
                        col,
                        1.9,
                    );
                    self.line(
                        &[(c + dx * 1.6, y + dy * 9.), (c + dx * 2.7, y + dy * 9.)],
                        col,
                        1.8,
                    );
                }
                for dx in [-11., 11.] {
                    self.line(&[(c + dx, y - 1.), (c + dx, y + 1.)], col, 1.8);
                }
                self.line(&[(c - 3., y), (c + 3., y)], col, 1.6);
                self.line(&[(c, y - 3.), (c, y + 3.)], col, 1.6);
            }
        }
    }

    fn camera(&mut self, x: f32, y: f32) {
        self.outline(rounded(x - 9., y - 5., 18., 12., 2.5), WHITE, 1.65);
        self.line(
            &[
                (x - 5., y - 5.),
                (x - 3., y - 8.),
                (x + 3., y - 8.),
                (x + 5., y - 5.),
            ],
            WHITE,
            1.65,
        );
        self.outline(circle(x, y + 1., 3.2), WHITE, 1.6);
    }

    fn menu(&mut self, p: &Preferences, hot: Action) {
        self.sheet(MENU_W as f32, MENU_H as f32, 17.);
        self.row("shot.save", 20., true);
        self.row("shot.timer", 154., true);
        for y in [133.5, 264.5] {
            self.line(&[(16., y), (224., y)], LINE, 1.);
        }
        for (item, y, key) in ROWS {
            let fixed = item == Action::AutoCopy && p.destination == Destination::Clipboard;
            let y = y as f32 + 16.;
            if hot == item && !fixed {
                self.fill(rounded(7., y - 15., 226., 30., 8.), BLUE);
            }
            let chosen = match item {
                Save(d) => d == p.destination,
                Timer(t) => t == p.delay,
                Preview => p.preview,
                Action::AutoCopy => p.auto_copy || fixed,
                _ => false,
            };
            if chosen {
                self.line(
                    &[(16., y), (20., y + 4.), (27., y - 4.)],
                    if hot == item { WHITE } else { LIGHT },
                    2.1,
                );
            }
            self.row(key, y, false);
            if fixed {
                self.fill(rounded(7., y - 15., 226., 30., 8.), [33, 36, 45, 115]);
            }
        }
    }

    fn toolbar(&mut self, p: &Preferences, hot: Action, options: bool, enabled: bool) {
        self.sheet(WIDTH as f32, HEIGHT as f32, 20.);
        for x in [51.5, 222.5] {
            self.line(&[(x, 14.), (x, 48.)], LINE, 1.);
        }
        for (item, left, w) in BAR {
            let (x, w) = (left as f32, w as f32);
            let c = x + w / 2.;
            let hit = hot == item;
            match item {
                Close => self.close(c, 31., hit),
                Action::Mode(mode) => {
                    let chosen = mode == p.mode;
                    if chosen || hit {
                        self.fill(
                            rounded(x, 9., w, 44., 11.),
                            if chosen { [60, 147, 255, 76] } else { HOVER },
                        );
                    }
                    if chosen {
                        self.outline(
                            rounded(x + 0.5, 9.5, w - 1., 43., 10.5),
                            [126, 193, 255, 125],
                            1.,
                        );
                    }
                    self.icon(
                        mode,
                        c,
                        31.,
                        if chosen { [155, 211, 255, 255] } else { WHITE },
                    );
                }
                Options => {
                    if hit || options {
                        self.fill(rounded(x, 11., w, 40., 11.), HOVER);
                    }
                    self.label(
                        self.lang.text("shot.options"),
                        (c - 10., 31.),
                        14.,
                        550,
                        WHITE,
                    );
                    let a = if options { -2. } else { 2. };
                    self.line(
                        &[(c + 44., 31. - a), (c + 48., 31. + a), (c + 52., 31. - a)],
                        SOFT,
                        1.8,
                    );
                    if p.delay > 0
                        || p.destination != Destination::Pictures
                        || !p.preview
                        || !p.auto_copy
                    {
                        self.fill(circle(c + 56., 20., 2.6), LIGHT);
                    }
                }
                Take => {
                    self.fill(
                        rounded(x, 10., w, 42., 12.),
                        if !enabled {
                            [255, 255, 255, 32]
                        } else if hit {
                            [52, 150, 255, 255]
                        } else {
                            BLUE
                        },
                    );
                    self.outline(rounded(x + 0.5, 10.5, w - 1., 41., 11.5), LINE, 1.);
                    self.camera(c - 31., 31.);
                    self.label(self.lang.text("shot.take"), (c + 13., 31.), 15., 650, WHITE);
                }
                _ => {}
            }
        }
    }
}

pub fn controls(
    pix: &mut Pixmap,
    brush: &mut Brush<'_>,
    layout: &Layout,
    p: &Preferences,
    hot: Action,
    options: bool,
    enabled: bool,
) {
    let bar = layout.bar;
    Canvas::new(pix, brush, bar.x, bar.y).toolbar(p, hot, options, enabled);
    if options {
        Canvas::new(pix, brush, layout.menu.x, layout.menu.y).menu(p, hot);
    } else if let Action::Mode(mode) = hot {
        let key = match mode {
            Mode::Area => "shot.area",
            Mode::Window => "shot.window",
            Mode::Screen => "shot.screen",
        };
        let (_, x, w) = BAR.iter().copied().find(|item| item.0 == hot).unwrap();
        let k = brush.k;
        let mut c = Canvas::new(
            pix,
            brush,
            bar.x + ((x + w / 2 - 78) as f32 * k) as i32,
            bar.y - (42. * k) as i32,
        );
        c.sheet(156., 32., 10.);
        c.label(c.lang.text(key), (78., 16.), 13., 550, WHITE);
    }
}

/// A dim, immutable copy is built once. During a drag, restore the selected
/// pixels with a row copy; no resampling or capture of the live overlay.
pub fn dim(source: &Pixmap) -> Pixmap {
    let mut out = source.clone();
    for px in out.data_mut().as_chunks_mut::<4>().0 {
        for c in &mut px[..3] {
            *c = (*c as u16 * 151 / 256) as u8;
        }
    }
    out
}

pub fn copy_rect(pix: &mut Pixmap, source: &Pixmap, r: Rect) {
    let stride = pix.width() as usize * 4;
    for y in r.y..r.bottom() {
        let start = y as usize * stride + r.x as usize * 4;
        let end = start + r.w as usize * 4;
        pix.data_mut()[start..end].copy_from_slice(&source.data()[start..end]);
    }
}

pub fn selection(pix: &mut Pixmap, source: &Pixmap, brush: &mut Brush<'_>, r: Rect, area: bool) {
    copy_rect(pix, source, r);
    let k = brush.k;
    let (w, h) = (r.w as f32 / k, r.h as f32 / k);
    let pw = pix.width() as f32 / k;
    let ph = pix.height() as f32 / k;
    let mut c = Canvas::new(pix, brush, r.x, r.y);
    let radius = if area { 0. } else { 7. };
    if !area {
        c.fill(rounded(0., 0., w, h, radius), [53, 151, 255, 36]);
    }
    c.outline(rounded(0., 0., w, h, radius), [0, 0, 0, 110], 3.);
    c.outline(
        rounded(0., 0., w, h, radius),
        if area { WHITE } else { LIGHT },
        if area { 1.5 } else { 2. },
    );
    if !area {
        return;
    }
    for (x, y) in r.handles() {
        let (x, y) = ((x - r.x) as f32 / k, (y - r.y) as f32 / k);
        c.fill(circle(x, y + 0.5, 5.), [0, 0, 0, 138]);
        c.fill(circle(x, y, 4.), WHITE);
    }
    let x = ((r.x as f32 + r.w as f32 * 0.5) / k).clamp(64., pw - 64.) - 62.;
    let bottom = r.bottom() as f32 / k;
    let y = if bottom + 42. < ph {
        bottom + 12.
    } else {
        (r.y as f32 / k - 40.).max(4.)
    };
    let mut c = Canvas::new(pix, brush, (x * k).round() as i32, (y * k).round() as i32);
    c.fill(rounded(0., 0., 124., 28., 9.), [18, 20, 28, 224]);
    c.outline(rounded(0.5, 0.5, 123., 27., 8.5), LINE, 1.);
    c.label(&format!("{} × {}", r.w, r.h), (62., 14.), 13., 600, WHITE);
}

pub fn countdown(brush: &mut Brush<'_>, left: u8, total: u8) -> Option<Pixmap> {
    let k = brush.k;
    let mut pix = Pixmap::new((116. * k) as u32, (56. * k) as u32)?;
    let mut c = Canvas::new(&mut pix, brush, 0, 0);
    c.sheet(116., 56., 21.);
    c.close(93., 27., true);
    c.camera(24., 26.);
    c.label(&left.to_string(), (56., 26.), 20., 650, WHITE);
    c.line(&[(19., 47.), (97., 47.)], LINE, 2.);
    c.line(
        &[(19., 47.), (19. + 78. * left as f32 / total as f32, 47.)],
        LIGHT,
        2.5,
    );
    Some(pix)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PreviewAction {
    Copy,
    Open,
    Close,
}

pub fn preview_hit((x, y): Point, copied: bool) -> PreviewAction {
    if copied || x >= 239 && y < 44 {
        PreviewAction::Close
    } else if y >= 151 && x < 142 {
        PreviewAction::Copy
    } else {
        PreviewAction::Open
    }
}

pub fn preview(
    brush: &mut Brush<'_>,
    image: &Pixmap,
    copied: bool,
    hot: Option<PreviewAction>,
) -> Option<Pixmap> {
    use tiny_skia::{FilterQuality, Mask, PixmapPaint};
    let k = brush.k;
    let mut pix = Pixmap::new((280. * k) as u32, (201. * k) as u32)?;
    let mut c = Canvas::new(&mut pix, brush, 0, 0);
    c.sheet(280., 201., 19.);
    c.fill(rounded(9., 9., 262., 142., 11.), [0, 0, 0, 88]);
    let w = image.width() as f32;
    let h = image.height() as f32;
    let s = (262. / w).min(142. / h) * k;
    let tr = Transform::from_row(s, 0., 0., s, 140. * k - w * s / 2., 80. * k - h * s / 2.);
    let mut mask = Mask::new(c.pix.width(), c.pix.height())?;
    mask.fill_path(
        &rounded(9., 9., 262., 142., 11.)?,
        FillRule::Winding,
        true,
        c.transform,
    );
    let paint = PixmapPaint {
        quality: FilterQuality::Bicubic,
        ..PixmapPaint::default()
    };
    c.pix
        .draw_pixmap(0, 0, image.as_ref(), &paint, tr, Some(&mask));
    c.outline(rounded(9., 9., 262., 142., 11.), LINE, 1.);
    c.fill(circle(254., 26., 11.), [13, 14, 20, 205]);
    c.close(254., 26., hot == Some(PreviewAction::Close));
    if copied {
        c.line(
            &[(29., 176.), (34., 181.), (43., 171.)],
            [106, 225, 164, 255],
            2.2,
        );
        c.label(c.lang.text("shot.copied"), (151., 175.), 14., 600, WHITE);
    } else {
        for (x, key, a) in [
            (9., "folder.copy", PreviewAction::Copy),
            (144., "folder.open", PreviewAction::Open),
        ] {
            c.fill(
                rounded(x, 158., 127., 34., 10.),
                if hot == Some(a) { BLUE } else { HOVER },
            );
            c.label(c.lang.text(key), (x + 63.5, 175.), 14., 600, WHITE);
        }
    }
    Some(pix)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bottom_selection_keeps_the_controls_interactive_on_the_right_monitor() {
        let monitor = Rect::new(1920, 0, 1280, 800);
        let area = Rect::new(2100, 300, 920, 500);
        let prefs = Preferences {
            mode: Mode::Area,
            area: Some(area),
            preview: true,
            auto_copy: true,
            destination: Destination::Pictures,
            delay: 0,
        };
        let panel = Layout::new(monitor, 1.5).placed(&prefs);
        assert!(panel.bar.bottom() < area.y);
        assert_eq!(panel.menu.clip(monitor), Some(panel.menu));
        assert_eq!(
            panel.hit((panel.bar.x + 450, panel.bar.y + 44), false),
            Options
        );
        assert_eq!(
            panel.hit((panel.menu.x + 120, panel.menu.y + 325), true),
            Timer(5)
        );
        assert_eq!(panel.hit((2500, 720), false), Outside);
    }
}
