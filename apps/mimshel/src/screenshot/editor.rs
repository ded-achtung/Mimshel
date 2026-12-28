use super::area::{Drag, Point, Rect};
use super::panel::{self, Action, Brush, Layout};
use super::{Mode, Preferences, Session, Target};
use crate::platform::{Event, Key, KeyPress, Result};
use mimshel_platform::Cursor;
use std::time::{Duration, Instant};
use tiny_skia::Pixmap;

struct Editor<'a> {
    prefs: &'a mut Preferences,
    layout: &'a Layout,
    screen: Rect,
    windows: Vec<(u32, Rect)>,
    window: Option<(u32, Rect)>,
    options: bool,
    hot: Action,
    pointer: Point,
    drag: Option<Drag>,
    before: Option<Rect>,
    quick: bool,
}

enum Step {
    Wait,
    Draw,
    Cancel,
    Capture(bool),
}

impl Editor<'_> {
    fn target(&self) -> Option<Target> {
        match self.prefs.mode {
            Mode::Screen => Some(Target::Screen),
            Mode::Window => self.window.map(|(w, _)| Target::Window(w)),
            Mode::Area => self.prefs.area.map(Target::Area),
        }
    }

    fn set_mode(&mut self, mode: Mode) -> Step {
        self.quick = false;
        self.options = false;
        self.prefs.mode = mode;
        if mode == Mode::Area && self.prefs.area.is_none() {
            self.prefs.area = Some(self.layout.monitor.initial());
        }
        self.hover(self.pointer);
        Step::Draw
    }

    fn hover(&mut self, p: Point) -> Step {
        self.pointer = p;
        if let Some(drag) = self.drag {
            let r = drag.update(p, self.screen);
            self.prefs.area = (r.w > 0 && r.h > 0).then_some(r);
            return Step::Draw;
        }
        let hot = if self.quick {
            Action::Outside
        } else {
            self.layout.placed(self.prefs).hit(p, self.options)
        };
        let mut dirty = self.hot != hot;
        self.hot = hot;
        if hot == Action::Outside && !self.options && self.prefs.mode == Mode::Window {
            let under = self.windows.iter().copied().find(|(_, r)| r.contains(p));
            dirty |= self.window != under;
            self.window = under;
        }
        if dirty { Step::Draw } else { Step::Wait }
    }

    fn key(&mut self, k: KeyPress) -> Step {
        match k.key {
            Key::Escape if self.options => {
                self.options = false;
                Step::Draw
            }
            Key::Escape => Step::Cancel,
            _ if self.drag.is_some() => Step::Wait,
            Key::Return => Step::Capture(k.ctrl),
            Key::Char(c) if k.ctrl && mimshel_core::input::latin(c) == 'c' => Step::Capture(true),
            Key::Char('1') => self.set_mode(Mode::Screen),
            Key::Char('2') => self.set_mode(Mode::Window),
            Key::Char('3') => self.set_mode(Mode::Area),
            Key::Char(' ') => self.set_mode(if self.prefs.mode == Mode::Window {
                Mode::Area
            } else {
                Mode::Window
            }),
            Key::Tab => self.set_mode(match (self.prefs.mode, k.shift) {
                (Mode::Screen, false) | (Mode::Area, true) => Mode::Window,
                (Mode::Window, false) | (Mode::Screen, true) => Mode::Area,
                _ => Mode::Screen,
            }),
            Key::Left | Key::Right | Key::Up | Key::Down
                if self.prefs.mode == Mode::Area && !self.options =>
            {
                let step = if k.shift { 10 } else { 1 };
                let (dx, dy) = match k.key {
                    Key::Left => (-step, 0),
                    Key::Right => (step, 0),
                    Key::Up => (0, -step),
                    _ => (0, step),
                };
                self.prefs.area = self.prefs.area.map(|r| r.offset(dx, dy, self.screen));
                Step::Draw
            }
            _ => Step::Wait,
        }
    }

    fn start_drag(&self) -> Drag {
        Drag::start(
            self.prefs.area,
            self.pointer,
            (7. * self.layout.scale).round() as i32,
        )
    }

    fn cursor(&self) -> Cursor {
        if self.options
            || self.drag.is_none() && self.hot != Action::Outside
            || self.prefs.mode != Mode::Area
        {
            return Cursor::Default;
        }
        match self.drag.unwrap_or_else(|| self.start_drag()) {
            Drag::Draw(_) => Cursor::Crosshair,
            Drag::Move(_, _) => Cursor::Move,
            Drag::Resize { fixed_x: None, .. } => Cursor::Vertical,
            Drag::Resize { fixed_y: None, .. } => Cursor::Horizontal,
            Drag::Resize {
                fixed_x: Some(x),
                fixed_y: Some(y),
                ..
            } => {
                if (self.pointer.0 < x) == (self.pointer.1 < y) {
                    Cursor::DiagonalDown
                } else {
                    Cursor::DiagonalUp
                }
            }
        }
    }

    fn click(&mut self, p: Point) -> Step {
        self.hover(p);
        match self.hot {
            Action::Close => return Step::Cancel,
            Action::Take => return Step::Capture(false),
            Action::Mode(m) => return self.set_mode(m),
            Action::Options => self.options = !self.options,
            Action::Save(d) => self.prefs.destination = d,
            Action::Timer(delay) => self.prefs.delay = delay,
            Action::Preview => self.prefs.preview = !self.prefs.preview,
            Action::AutoCopy if self.prefs.destination != super::Destination::Clipboard => {
                self.prefs.auto_copy = !self.prefs.auto_copy;
            }
            Action::AutoCopy => return Step::Wait,
            Action::Panel => return Step::Wait,
            Action::Outside if self.options => self.options = false,
            Action::Outside if self.prefs.mode == Mode::Area => {
                self.before = self.prefs.area;
                self.drag = Some(self.start_drag());
                self.hover(p);
            }
            Action::Outside => return Step::Capture(false),
        }
        Step::Draw
    }

    fn event(&mut self, ev: Event, id: u32) -> Step {
        match ev {
            Event::Key(k) => self.key(k),
            Event::Motion { x, y, window } | Event::Enter { x, y, window } if window == id => {
                self.hover((x.into(), y.into()))
            }
            Event::Button {
                button: 1,
                x,
                y,
                window,
            } if window == id => self.click((x.into(), y.into())),
            Event::Button { button: 3, .. } => Step::Cancel,
            Event::Release {
                button: 1, x, y, ..
            } if self.drag.is_some() => {
                self.hover((x.into(), y.into()));
                self.drag = None;
                if self.prefs.area.is_none() {
                    self.prefs.area = self.before;
                } else if self.quick {
                    return Step::Capture(false);
                }
                self.hover(self.pointer);
                Step::Draw
            }
            Event::Expose { window } if window == id => Step::Draw,
            Event::Close { window } if window == id => Step::Cancel,
            _ => Step::Wait,
        }
    }

    /// Reuse a single full-size buffer. During a drag only the old selection
    /// and its overlay need erasing. Controls and mode changes redraw fully.
    fn frame(
        &self,
        source: &Pixmap,
        dim: &Pixmap,
        brush: &mut Brush<'_>,
        pix: &mut Pixmap,
        previous: &mut Option<Rect>,
    ) -> Rect {
        let selection = match self.prefs.mode {
            Mode::Area => self.prefs.area,
            Mode::Window => self.window.map(|(_, r)| r),
            Mode::Screen => None,
        };
        let region = selection
            .filter(|_| self.drag.is_some() && self.prefs.mode == Mode::Area)
            .and_then(|r| {
                // The 124-point size label can be clamped to either edge,
                // entirely on one side of a very narrow selection.
                let dx = (132. * brush.k).ceil() as i32 + 2;
                let dy = (48. * brush.k).ceil() as i32 + 2;
                Rect::new(r.x - dx, r.y - dy, r.w + 2 * dx, r.h + 2 * dy).clip(self.screen)
            });
        let changed = if let (Some(old), Some(new)) = (*previous, region) {
            panel::copy_rect(pix, dim, old);
            let x = old.x.min(new.x);
            let y = old.y.min(new.y);
            Rect::new(
                x,
                y,
                old.right().max(new.right()) - x,
                old.bottom().max(new.bottom()) - y,
            )
        } else {
            let background = if self.prefs.mode == Mode::Screen
                || self.prefs.mode == Mode::Area && selection.is_none()
            {
                source
            } else {
                dim
            };
            pix.data_mut().copy_from_slice(background.data());
            self.screen
        };
        *previous = region;
        if let Some(r) = selection {
            panel::selection(pix, source, brush, r, self.prefs.mode == Mode::Area);
        }
        if self.drag.is_none() && !self.quick {
            panel::controls(
                pix,
                brush,
                &self.layout.placed(self.prefs),
                self.prefs,
                self.hot,
                self.options,
                self.target().is_some(),
            );
        }
        changed
    }

    fn interact(
        &mut self,
        session: &Session,
        brush: &mut Brush<'_>,
        source: &Pixmap,
    ) -> Result<Option<(Target, bool)>> {
        let d = &session.d;
        let popup = d.create_popup("screenshot")?;
        let dim = panel::dim(source);
        self.hover(self.pointer);
        let mut frame =
            Pixmap::new(source.width(), source.height()).ok_or("screenshot dimensions")?;
        let mut previous = None;
        self.frame(source, &dim, brush, &mut frame, &mut previous);
        let size = (source.width() as u16, source.height() as u16);
        popup.show_passive(d, 0, 0, size.0, size.1)?;
        d.focus_overlay(popup.id())?;
        popup.present(d, &frame)?;
        let mut cursor = Cursor::Default;
        let mut last_input = Instant::now();
        let mut last_frame = Instant::now();
        let mut last_check = Instant::now();
        let mut dirty = false;
        let result = 'editing: loop {
            let shape = self.cursor();
            if shape != cursor {
                d.cursor(popup.id(), shape)?;
                cursor = shape;
            }
            if last_check.elapsed() >= Duration::from_millis(100) {
                if session.cancelled()?
                    || last_input.elapsed() >= Duration::from_secs(120)
                    || !d.focused(popup.id())?
                    || d.screen_pixels() != size
                {
                    break None;
                }
                last_check = Instant::now();
            }
            let wait = if dirty {
                Duration::from_millis(16).saturating_sub(last_frame.elapsed())
            } else {
                Duration::from_millis(100)
            };
            if let Some(ev) = session.next(wait)? {
                for ev in std::iter::once(ev).chain(session.events.try_iter().take(128)) {
                    if matches!(ev, Event::Expose { .. }) {
                        previous = None;
                    }
                    match self.event(ev, popup.id()) {
                        Step::Cancel => break 'editing None,
                        Step::Capture(copy) => {
                            if let Some(target) = self.target() {
                                break 'editing Some((target, copy));
                            }
                        }
                        Step::Draw => dirty = true,
                        Step::Wait => {}
                    }
                    last_input = Instant::now();
                }
            }
            if dirty && last_frame.elapsed() >= Duration::from_millis(16) {
                last_frame = Instant::now();
                let r = self.frame(source, &dim, brush, &mut frame, &mut previous);
                // Large uploads benefit from the full-window shared memory path.
                if i64::from(r.w) * i64::from(r.h) * 2
                    >= i64::from(self.screen.w) * i64::from(self.screen.h)
                {
                    popup.present(d, &frame)?;
                } else {
                    popup.present_rect(
                        d,
                        &frame,
                        (r.x as u32, r.y as u32, r.right() as u32, r.bottom() as u32),
                    )?;
                }
                dirty = false;
            }
        };
        if d.focused(popup.id())? {
            d.restore_focus()?;
        }
        popup.hide_passive(d)?;
        d.sync()?;
        Ok(result)
    }
}

pub fn select(
    session: &Session,
    brush: &mut Brush<'_>,
    source: &Pixmap,
    prefs: &mut Preferences,
    quick: Option<Mode>,
) -> Result<Option<(Target, bool)>> {
    let d = &session.d;
    let screen = Rect::new(0, 0, source.width() as i32, source.height() as i32);
    let monitor = session.layout.monitor;
    let windows = d
        .program_windows()
        .into_iter()
        .rev()
        .filter_map(|id| {
            if !d.viewable(id) || d.window_info(id)?.minimized {
                return None;
            }
            Some((id, Rect::from_frame(d.window_frame(id)?).clip(screen)?))
        })
        .collect();
    if let Some(m) = quick {
        prefs.mode = m;
    }
    prefs.area = if quick == Some(Mode::Area) {
        None
    } else {
        Some(
            prefs
                .area
                .filter(|r| r.clip(screen) == Some(*r) && r.clip(monitor).is_some())
                .unwrap_or_else(|| monitor.initial()),
        )
    };
    let pointer = d
        .pointer_position()
        .map_or((0, 0), |(x, y)| (x.into(), y.into()));
    let mut editor = Editor {
        screen,
        windows,
        window: None,
        prefs,
        layout: &session.layout,
        options: false,
        hot: Action::Outside,
        pointer,
        drag: None,
        before: None,
        quick: quick.is_some(),
    };
    editor.interact(session, brush, source)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mimshel_core::i18n::Language;
    use mimshel_text::Fonts;

    fn compare(w: i32, h: i32, k: f32) {
        let screen = Rect::new(0, 0, w, h);
        let mut source = Pixmap::new(w as u32, h as u32).unwrap();
        source.fill(tiny_skia::Color::from_rgba8(141, 201, 253, 255));
        let dim = panel::dim(&source);
        let layout = Layout::new(screen, k);
        let mut prefs = Preferences {
            mode: Mode::Area,
            area: None,
            preview: true,
            auto_copy: true,
            destination: crate::screenshot::Destination::Pictures,
            delay: 0,
        };
        let mut brush = Brush {
            fonts: &mut Fonts::new("DejaVu Sans"),
            lang: Language::En,
            k,
        };
        let mut editor = Editor {
            prefs: &mut prefs,
            layout: &layout,
            screen,
            windows: vec![],
            window: None,
            options: false,
            hot: Action::Outside,
            pointer: (0, 0),
            drag: Some(Drag::Draw((0, 0))),
            before: None,
            quick: false,
        };
        let mut previous = None;
        let mut frame = source.clone();
        let mut reference = source.clone();
        let mut shown = source.clone();
        let mut full = vec![];
        let mut partial = vec![];
        for r in [
            Rect::new(0, 0, 1, 7),
            Rect::new(20, 18, 200, 94),
            Rect::new(10, 14, 230, 200),
            Rect::new(11, 21, 250, 180),
            Rect::new(20, 27, 299, 150),
            Rect::new(w - 2, h - 5, 2, 5),
            Rect::new(w - 40, h - 30, 33, 23),
        ] {
            editor.prefs.area = Some(r);
            let start = Instant::now();
            let rect = editor.frame(&source, &dim, &mut brush, &mut frame, &mut previous);
            let elapsed = start.elapsed().as_micros();
            let start = Instant::now();
            editor.frame(&source, &dim, &mut brush, &mut reference, &mut None);
            if rect != screen {
                full.push(start.elapsed().as_micros());
                partial.push(elapsed);
            }
            panel::copy_rect(&mut shown, &frame, rect);
            assert!(
                reference.data() == shown.data(),
                "partial redraw at {r:?} with scale {k}"
            );
        }
        assert!(!partial.is_empty());
        eprintln!("selection {w}x{h} k={k} full_us={full:?} partial_us={partial:?}");
        editor.drag = None;
        assert_eq!(
            editor.frame(&source, &dim, &mut brush, &mut frame, &mut previous),
            screen
        );
        editor.prefs.mode = Mode::Screen;
        editor.quick = true;
        assert_eq!(
            editor.frame(&source, &dim, &mut brush, &mut frame, &mut previous),
            screen
        );
        assert!(frame.data() == source.data());
    }

    #[test]
    fn drag_damage_matches_full_frames() {
        compare(1280, 720, 1.);
        compare(1280, 720, 1.5);
    }

    #[test]
    #[ignore = "large synthetic 4K buffers"]
    fn drag_damage_4k() {
        compare(3840, 2160, 2.);
    }
}
