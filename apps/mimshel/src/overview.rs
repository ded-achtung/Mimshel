//! Window overview. Only the visible page retains reduced previews and
//! all of them are released when the overview closes.
use crate::platform::{Display, Event, Key, Result};
use mimshel_core::{
    i18n::{Language, t},
    theme::current as theme,
    windows::WindowInfo,
};
use mimshel_render::Canvas;
use mimshel_text::{Fonts, Style};
use mimshel_widgets::shape::{paint, rounded};
use tiny_skia::{FillRule, FilterQuality, Pixmap, PixmapPaint, Transform};

#[derive(Default)]
pub struct Overview {
    windows: Vec<WindowInfo>,
    selected: usize,
    cols: usize,
    capacity: usize,
    hits: Vec<(usize, (f32, f32, f32, f32))>,
    previews: Vec<Option<Pixmap>>,
}

pub enum Response {
    Activate(u32),
    Close,
    Redraw,
    Ignore,
}

impl Overview {
    pub fn open(d: &Display) -> Self {
        let windows: Vec<_> = d
            .program_windows()
            .into_iter()
            .rev()
            .filter_map(|w| d.window_info(w))
            .collect();
        let (w, h) = d.screen_size();
        let max_cols = (usize::from(w) / 260).clamp(1, 4);
        let rows = (usize::from(h.saturating_sub(130)) / 185).clamp(1, 3);
        let cols = (windows.len() as f32).sqrt().ceil() as usize;
        let active = d.active_window();
        let selected = windows
            .iter()
            .position(|w| Some(w.id) == active)
            .unwrap_or(0);
        Self {
            windows,
            selected,
            cols: cols.clamp(1, max_cols),
            capacity: cols.clamp(1, max_cols) * rows,
            ..Self::default()
        }
    }

    fn hit(&self, x: i16, y: i16) -> Option<usize> {
        let (x, y) = (f32::from(x), f32::from(y));
        self.hits
            .iter()
            .find(|(_, (a, b, w, h))| x >= *a && x < a + w && y >= *b && y < b + h)
            .map(|h| h.0)
    }

    pub fn event(&mut self, ev: Event) -> Response {
        let n = self.windows.len();
        let next = match ev {
            Event::Key(k) if k.key == Key::Escape => return Response::Close,
            Event::Button {
                button: 1, x, y, ..
            } => {
                return self
                    .hit(x, y)
                    .map_or(Response::Close, |i| Response::Activate(self.windows[i].id));
            }
            Event::Button { button: 3, .. } => return Response::Close,
            Event::Key(_) if n == 0 => return Response::Close,
            _ if n == 0 => return Response::Ignore,
            Event::Motion { x, y, .. } => self.hit(x, y).unwrap_or(self.selected),
            Event::Button { button: 4, .. } => self.selected.saturating_sub(self.capacity),
            Event::Button { button: 5, .. } => (self.selected + self.capacity).min(n - 1),
            Event::Key(k) => match k.key {
                Key::Return => return Response::Activate(self.windows[self.selected].id),
                Key::Up => self.selected.saturating_sub(self.cols),
                Key::Down => (self.selected + self.cols).min(n - 1),
                Key::PageUp => self.selected.saturating_sub(self.capacity),
                Key::PageDown => (self.selected + self.capacity).min(n - 1),
                Key::Tab if k.shift => (self.selected + n - 1) % n,
                Key::Left => (self.selected + n - 1) % n,
                Key::Right | Key::Tab => (self.selected + 1) % n,
                _ => return Response::Ignore,
            },
            _ => return Response::Ignore,
        };
        if next == self.selected {
            return Response::Ignore;
        }
        if next / self.capacity != self.selected / self.capacity {
            self.previews.clear();
        }
        self.selected = next;
        Response::Redraw
    }

    pub fn render(&mut self, d: &Display, fonts: &mut Fonts, lang: Language) -> Result<Canvas> {
        let (width, height) = d.screen_size();
        let mut frame = Canvas::new(width.into(), height.into()).ok_or("empty screen")?;
        let (w, h) = (f32::from(width), f32::from(height));
        let p = theme();
        fill(&mut frame, (0., 0., w, h), 0., p.bg());
        let page = self.selected / self.capacity;
        let pages = self.windows.len().div_ceil(self.capacity);
        let mut title = t(lang, "trackpad.overview").to_string();
        if pages > 1 {
            title.push_str(&format!("   {} / {pages}", page + 1));
        }
        let header = Style {
            color: p.text(),
            size: 22.,
            weight: 600,
        };
        let caption = Style {
            color: p.text(),
            size: 14.,
            weight: 600,
        };
        let hint = Style {
            color: p.muted(),
            size: 14.,
            weight: 400,
        };
        let center =
            |f: &mut Fonts, s: &str, style: &Style| ((w - f.measure(s, style)) * 0.5).max(10.);
        let tx = center(fonts, &title, &header);
        fonts.draw(&mut frame, &title, &header, tx, 26., Some(w - 20.));
        let help = t(lang, "trackpad.overview_hint");
        let tx = center(fonts, help, &hint);
        fonts.draw(&mut frame, help, &hint, tx, h - 43., Some(w - 20.));
        if self.windows.is_empty() {
            let empty = t(lang, "trackpad.empty");
            let tx = center(fonts, empty, &caption);
            fonts.draw(&mut frame, empty, &caption, tx, h / 2., Some(w - 20.));
            return Ok(frame);
        }
        let start = page * self.capacity;
        let items = &self.windows[start..(start + self.capacity).min(self.windows.len())];
        let rows = items.len().div_ceil(self.cols);
        let gap = 18.;
        let cw = ((w - 58. - gap) / self.cols as f32 - gap).clamp(80., 600.);
        let ch = ((h - 114. - gap) / rows as f32 - gap).clamp(68., cw * 0.68 + 38.);
        let top = (h + 16. - (ch + gap) * rows as f32 + gap) / 2.;
        self.hits.clear();
        for (i, info) in items.iter().enumerate() {
            let row = i / self.cols;
            let cols = self.cols.min(items.len() - row * self.cols);
            let x = (w - (cw + gap) * cols as f32 + gap) / 2. + (cw + gap) * (i % self.cols) as f32;
            let y = top + row as f32 * (ch + gap);
            self.hits.push((start + i, (x, y, cw, ch)));
            let active = start + i == self.selected;
            fill(
                &mut frame,
                (x - 2., y - 2., cw + 4., ch + 4.),
                16.,
                if active { p.accent } else { p.line() },
            );
            fill(
                &mut frame,
                (x, y, cw, ch),
                14.,
                if active { p.selected() } else { p.panel() },
            );
            if self.previews.len() <= i {
                let image = if info.minimized {
                    None
                } else {
                    d.capture_window(info.id)
                };
                let thumb = image
                    .and_then(|im| thumbnail(&im, d.scale(), cw - 28., ch - 57.))
                    .or_else(|| d.window_icon(info.id, 64));
                self.previews.push(thumb);
            }
            if let Some(im) = &self.previews[i] {
                let k = 1. / d.scale();
                let dx = x + (cw - im.width() as f32 * k) / 2.;
                let dy = y + (ch - 33. - im.height() as f32 * k) / 2.;
                frame.draw_icon(im.as_ref(), dx, dy, &PixmapPaint::default());
            } else {
                let label = &info.class;
                let tx = x + ((cw - fonts.measure(label, &header)) * 0.5).max(10.);
                fonts.draw(
                    &mut frame,
                    label,
                    &header,
                    tx,
                    y + ch / 2. - 28.,
                    Some(cw - 20.),
                );
            }
            let label = if info.title.is_empty() {
                &info.class
            } else {
                &info.title
            };
            let tx = x + ((cw - fonts.measure(label, &caption)) * 0.5).max(12.);
            fonts.draw(
                &mut frame,
                label,
                &caption,
                tx,
                y + ch - 33.,
                Some(cw - 24.),
            );
        }
        Ok(frame)
    }
}

fn thumbnail(src: &Pixmap, scale: f32, w: f32, h: f32) -> Option<Pixmap> {
    let k = (scale * w / src.width() as f32)
        .min(scale * h / src.height() as f32)
        .min(1.);
    let mut dst = Pixmap::new(
        (src.width() as f32 * k) as u32,
        (src.height() as f32 * k) as u32,
    )?;
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    dst.draw_pixmap(
        0,
        0,
        src.as_ref(),
        &paint,
        Transform::from_scale(k, k),
        None,
    );
    Some(dst)
}

fn fill(frame: &mut Canvas, (x, y, w, h): (f32, f32, f32, f32), r: f32, rgba: [u8; 4]) {
    if let Some(shape) = rounded(x, y, w, h, r) {
        frame.fill_path(
            &shape,
            &paint(rgba),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}
