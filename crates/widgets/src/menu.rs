//! Меню, как на Mac: тёмное, со скруглёнными углами, синей подсветкой пункта,
//! галочками и разделителями. Одно на всех — меню значка дока, меню яблока в
//! строке меню. Что делает пункт, решает тот, кто меню открыл (команда `C`).
//! Здесь только состояние, наведение, клавиши и рисование в картинку; окно
//! для меню — у службы.

use mimshel_core::input::Key;
use mimshel_core::theme::current as theme;
use mimshel_render::Canvas;
use mimshel_text::{Fonts, Style};
use tiny_skia::{FillRule, LineCap, LineJoin, PathBuilder, Stroke, Transform};

use crate::shape::{paint, rounded};

#[derive(Debug, Clone, PartialEq)]
pub struct MenuEntry<C> {
    pub label: String,
    pub command: C,
    /// Галочка слева (у «Оставить в Dock», когда значок закреплён).
    pub checked: bool,
    /// Перед пунктом — разделительная линия.
    pub separator_before: bool,
    /// Неактивный пункт — серый, не подсвечивается и не выбирается.
    pub enabled: bool,
    /// С отступом (пункт подменю, показанного внутри меню).
    pub indent: bool,
}

/// Чем закончилось действие в меню.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuResult<C> {
    Nothing,
    /// Подсветка сдвинулась — перерисовать.
    Redraw,
    Close,
    Run(C),
}

/// Открытое меню.
#[derive(Debug, Clone, PartialEq)]
pub struct Menu<C> {
    /// Для чего открыто меню (например, ключ значка дока).
    pub key: String,
    pub entries: Vec<MenuEntry<C>>,
    /// Пункт под указателем или выбранный стрелками.
    pub hover: Option<usize>,
    width: f32,
    scroll: Option<Scroll>,
}

/// Only the leading, uniform list scrolls. Commands below it stay fixed.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Scroll {
    first: usize,
    visible: usize,
    count: usize,
}

/// Поля сверху и снизу, высота пункта и разделителя.
const PAD: f32 = 5.0;
const ROW: f32 = 22.0;
const SEPARATOR: f32 = 11.0;
/// Слева — место под галочку, справа — поле.
const LEFT: f32 = 26.0;
const RIGHT: f32 = 20.0;
const MIN_WIDTH: f32 = 170.0;
/// Длинные заголовки окон обрезаются «…».
const MAX_WIDTH: f32 = 380.0;
/// Подсветка пункта отступает от краёв меню.
const INSET: f32 = 5.0;
const RADIUS: f32 = 8.0;

fn text_style() -> Style {
    Style {
        size: 13.5,
        color: theme().text(),
        weight: 400,
    }
}
fn disabled_style() -> Style {
    Style {
        color: theme().muted(),
        ..text_style()
    }
}
/// Отступ пунктов подменю.
const INDENT: f32 = 14.0;

impl<C: Copy> Menu<C> {
    pub fn new(key: String, entries: Vec<MenuEntry<C>>) -> Menu<C> {
        Menu {
            key,
            entries,
            hover: None,
            width: MIN_WIDTH,
            scroll: None,
        }
    }

    /// Keep the menu within `max_h` points: entries that do not fit are
    /// dropped and the last row becomes a grey «…». A menu from another
    /// program (a global menu with its submenus shown inside, a tray menu)
    /// can be any length; one taller than the screen had rows nobody could
    /// reach, and thousands of rows meant a picture of hundreds of megabytes
    /// in the service. For menus with a fixed footer use scroll_prefix.
    pub fn fit(&mut self, max_h: f32) {
        self.scroll = None;
        if self.height() <= max_h {
            return;
        }
        while self.entries.len() > 1 && self.height() > max_h {
            self.entries.pop();
        }
        if let Some(last) = self.entries.last_mut() {
            last.label = "…".into();
            last.enabled = false;
            last.checked = false;
        }
        self.hover = None;
    }

    /// Limit a leading list of equally spaced rows, keeping the entries
    /// and their original indices for pointer and keyboard commands.
    pub fn scroll_prefix(&mut self, count: usize, max_h: f32) {
        self.scroll = None;
        if count == 0 || count > self.entries.len() {
            return;
        }
        let fixed = self.height() - count as f32 * ROW;
        let visible = (((max_h - fixed) / ROW).floor() as usize).max(1);
        if visible < count {
            self.scroll = Some(Scroll {
                first: 0,
                visible,
                count,
            });
            self.reveal_hover();
        }
    }

    fn reveal_hover(&mut self) {
        if let Some(s) = &mut self.scroll
            && let Some(i) = self.hover.filter(|&i| i < s.count)
        {
            s.first = s.first.clamp((i + 1).saturating_sub(s.visible), i);
        }
    }

    pub fn scroll_by(&mut self, rows: isize) -> MenuResult<C> {
        let Some(s) = &mut self.scroll else {
            return MenuResult::Nothing;
        };
        let first = s.first.saturating_add_signed(rows).min(s.count - s.visible);
        if s.first == first {
            return MenuResult::Nothing;
        }
        s.first = first;
        // Enter must never activate a row that was scrolled out of view.
        self.hover = None;
        MenuResult::Redraw
    }

    /// Размер меню в пикселях (по самой длинной надписи).
    pub fn measure(&mut self, fonts: &mut Fonts) -> (u32, u32) {
        let text = self
            .entries
            .iter()
            .map(|e| fonts.measure(&e.label, &text_style()) + if e.indent { INDENT } else { 0.0 })
            .fold(0.0, f32::max);
        self.width = (LEFT + text + RIGHT).clamp(MIN_WIDTH, MAX_WIDTH).ceil();
        (self.width as u32, self.height() as u32)
    }

    fn height(&self) -> f32 {
        self.rows()
            .last()
            .map_or(2.0 * PAD, |&(_, y)| y + ROW + PAD)
    }

    /// Пункты и верх каждого.
    fn rows(&self) -> Vec<(usize, f32)> {
        let mut y = PAD;
        let mut out = Vec::new();
        let (first, end, footer) = self
            .scroll
            .map_or((0, 0, 0), |s| (s.first, s.first + s.visible, s.count));
        for i in (first..end).chain(footer..self.entries.len()) {
            let e = &self.entries[i];
            if e.separator_before && i > 0 {
                y += SEPARATOR;
            }
            out.push((i, y));
            y += ROW;
        }
        out
    }

    /// Пункт в точке меню `(x, y)`.
    pub fn entry_at(&self, x: f32, y: f32) -> Option<usize> {
        if x < 0.0 || x >= self.width {
            return None;
        }
        self.rows()
            .into_iter()
            .find(|&(_, top)| y >= top && y < top + ROW)
            .map(|(i, _)| i)
    }

    /// Указатель сдвинулся (координаты меню). `true` — подсветка поменялась.
    pub fn motion(&mut self, x: f32, y: f32) -> bool {
        let hover = self.entry_at(x, y).filter(|&i| self.entries[i].enabled);
        let changed = hover != self.hover;
        self.hover = hover;
        changed
    }

    /// Клик в точке меню; за краями меню — закрыть.
    pub fn click(&self, x: f32, y: f32) -> MenuResult<C> {
        if let Some(i) = self.entry_at(x, y) {
            if !self.entries[i].enabled {
                return MenuResult::Nothing;
            }
            return MenuResult::Run(self.entries[i].command);
        }
        let inside = x >= 0.0 && x < self.width && y >= 0.0 && y < self.height();
        if inside {
            MenuResult::Nothing
        } else {
            MenuResult::Close
        }
    }

    /// Стрелки — выбор пункта по кругу, Enter — выполнить, Esc — закрыть.
    pub fn key(&mut self, key: Key) -> MenuResult<C> {
        let n = self.entries.len();
        if !self.entries.iter().any(|e| e.enabled) {
            return MenuResult::Close;
        }
        // Следующий доступный пункт по кругу (неактивные пропускаем).
        let step = |from: usize, forward: bool| {
            let mut i = from;
            loop {
                i = if forward {
                    (i + 1) % n
                } else {
                    (i + n - 1) % n
                };
                if self.entries[i].enabled {
                    return i;
                }
            }
        };
        match key {
            Key::Down => {
                let before = self
                    .scroll
                    .map_or(0, |s| s.first)
                    .checked_sub(1)
                    .unwrap_or(n - 1);
                self.hover = Some(step(self.hover.unwrap_or(before), true));
                self.reveal_hover();
                MenuResult::Redraw
            }
            Key::Up => {
                self.hover = Some(step(self.hover.unwrap_or(0), false));
                self.reveal_hover();
                MenuResult::Redraw
            }
            Key::PageUp | Key::PageDown if self.scroll.is_some() => {
                let s = self.scroll.unwrap();
                let current = self.hover.unwrap_or(s.first);
                let i = if key == Key::PageUp {
                    current.saturating_sub(s.visible)
                } else {
                    (current + s.visible).min(s.count - 1)
                };
                self.hover = Some(if self.entries[i].enabled {
                    i
                } else {
                    step(i, key == Key::PageDown)
                });
                self.reveal_hover();
                MenuResult::Redraw
            }
            Key::Return => match self.hover {
                Some(i) => MenuResult::Run(self.entries[i].command),
                None => MenuResult::Nothing,
            },
            Key::Escape => MenuResult::Close,
            _ => MenuResult::Nothing,
        }
    }

    /// Рисует меню (размер — из [`Menu::measure`]).
    pub fn render(&self, fonts: &mut Fonts) -> Canvas {
        let (w, h) = (self.width, self.height());
        let mut pm = Canvas::new(w as u32, h as u32).expect("размер не нулевой");
        if let Some(r) = rounded(0.0, 0.0, w, h, RADIUS) {
            pm.fill_path(
                &r,
                &paint(theme().popup()),
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
        if let Some(r) = rounded(0.5, 0.5, w - 1.0, h - 1.0, RADIUS - 0.5) {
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
        for (i, top) in self.rows() {
            let e = &self.entries[i];
            if e.separator_before && i > 0 {
                let y = (top - SEPARATOR / 2.0).round();
                if let Some(r) =
                    tiny_skia::Rect::from_xywh(INSET + 5.0, y, w - 2.0 * INSET - 10.0, 1.0)
                {
                    pm.fill_rect(r, &paint(theme().line()), Transform::identity(), None);
                }
            }
            if self.hover == Some(i)
                && let Some(r) = rounded(INSET, top, w - 2.0 * INSET, ROW, 4.0)
            {
                pm.fill_path(
                    &r,
                    &paint(theme().selected()),
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
            let left = if e.indent { LEFT + INDENT } else { LEFT };
            if e.checked {
                check(&mut pm, left - 15.0, top + ROW / 2.0);
            }
            let ty = top + ((ROW - text_style().line_height()) / 2.0).round();
            let style = if e.enabled {
                text_style()
            } else {
                disabled_style()
            };
            fonts.draw(&mut pm, &e.label, &style, left, ty, Some(w - left - 8.0));
        }
        if let Some(s) = self.scroll {
            let track = s.visible as f32 * ROW;
            let thumb = (track * s.visible as f32 / s.count as f32).max(8.0);
            let top = PAD + (track - thumb) * s.first as f32 / (s.count - s.visible) as f32;
            if let Some(path) = rounded(w - 5.0, top, 3.0, thumb, 1.5) {
                pm.fill_path(
                    &path,
                    &paint(theme().muted()),
                    FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
        pm
    }
}

/// Галочка с серединой по высоте `y`.
fn check(pm: &mut Canvas, x: f32, y: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(x, y);
    pb.line_to(x + 3.5, y + 3.5);
    pb.line_to(x + 10.0, y - 4.0);
    let Some(path) = pb.finish() else {
        return;
    };
    let stroke = Stroke {
        width: 1.8,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    pm.stroke_path(
        &path,
        &paint(text_style().color),
        &stroke,
        Transform::identity(),
        None,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum MenuCommand {
        Launch,
        TogglePin,
        Quit,
    }

    fn menu() -> Menu<MenuCommand> {
        let entry = |label: &str, command, separator_before| MenuEntry {
            label: label.into(),
            command,
            checked: command == MenuCommand::TogglePin,
            separator_before,
            enabled: true,
            indent: false,
        };
        let mut tall = Menu::new(
            "tall".into(),
            (0..500)
                .map(|i| entry(&format!("пункт {i}"), MenuCommand::Launch, false))
                .collect(),
        );
        tall.fit(400.0);
        assert!(tall.height() <= 400.0 && tall.entries.len() > 10);
        let last = tall.entries.last().unwrap();
        assert!(last.label == "…" && !last.enabled);
        Menu::new(
            "firefox.desktop".into(),
            vec![
                entry("Новое окно", MenuCommand::Launch, false),
                entry("Оставить в Dock", MenuCommand::TogglePin, true),
                entry("Завершить", MenuCommand::Quit, true),
            ],
        )
    }

    #[test]
    fn hit_testing_skips_separators() {
        let m = menu();
        assert_eq!(m.entry_at(50.0, PAD + 1.0), Some(0));
        // Между первым и вторым — разделитель.
        assert_eq!(m.entry_at(50.0, PAD + ROW + 2.0), None);
        assert_eq!(m.entry_at(50.0, PAD + ROW + SEPARATOR + 1.0), Some(1));
        assert_eq!(m.entry_at(-1.0, PAD + 1.0), None);

        assert_eq!(
            m.click(50.0, PAD + ROW + SEPARATOR + 1.0),
            MenuResult::Run(MenuCommand::TogglePin)
        );
        assert_eq!(m.click(50.0, PAD + ROW + 2.0), MenuResult::Nothing);
        assert_eq!(m.click(50.0, -20.0), MenuResult::Close, "клик мимо");
    }

    #[test]
    fn disabled_entries_are_skipped() {
        let mut m = menu();
        m.entries[1].enabled = false;
        // Ни подсветки, ни выбора у неактивного пункта.
        let y1 = PAD + ROW + SEPARATOR + 1.0;
        assert!(!m.motion(50.0, y1) || m.hover.is_none());
        assert_eq!(m.click(50.0, y1), MenuResult::Nothing);
        // Стрелки перескакивают через него.
        m.hover = Some(0);
        m.key(Key::Down);
        assert_eq!(m.hover, Some(2));
        m.key(Key::Up);
        assert_eq!(m.hover, Some(0));
    }

    #[test]
    fn keys_wrap_around() {
        let mut m = menu();
        assert_eq!(m.key(Key::Return), MenuResult::Nothing);
        m.key(Key::Up);
        assert_eq!(m.hover, Some(2));
        m.key(Key::Down);
        assert_eq!(m.hover, Some(0));
        m.key(Key::Down);
        assert_eq!(m.key(Key::Return), MenuResult::Run(MenuCommand::TogglePin));
        assert_eq!(m.key(Key::Escape), MenuResult::Close);
    }

    #[test]
    fn list_scroll_keeps_commands_visible_and_enter_aligned() {
        let mut m = menu();
        for _ in 0..23 {
            m.entries.insert(0, m.entries[0].clone());
        }
        m.scroll_prefix(24, 200.0);
        let h = m.height();
        assert!(h <= 200.0);
        let first = PAD + 3.0;
        let last = h - PAD - 3.0;
        assert_eq!(m.entry_at(20.0, first), Some(0));
        assert_eq!(m.entry_at(20.0, last), Some(25));
        m.motion(20.0, first);
        assert_eq!(m.scroll_by(4), MenuResult::Redraw);
        assert_eq!(m.key(Key::Return), MenuResult::Nothing);
        assert_eq!(m.entry_at(20.0, first), Some(4));
        assert_eq!(m.entry_at(20.0, last), Some(25));
        m.key(Key::Down);
        assert_eq!(m.hover, Some(4));
        for _ in 0..19 {
            m.key(Key::Down);
        }
        assert!(m.rows().iter().any(|&(i, _)| Some(i) == m.hover && i == 23));
        m.key(Key::Down);
        assert_eq!(m.key(Key::Return), MenuResult::Run(MenuCommand::TogglePin));
        m.key(Key::Up);
        m.key(Key::PageUp);
        assert!(m.rows().iter().any(|&(i, _)| Some(i) == m.hover));
        assert_eq!(m.height(), h);
    }

    #[test]
    fn renders_with_hover() {
        let mut fonts = Fonts::new("Inter");
        let mut m = menu();
        let (w, h) = m.measure(&mut fonts);
        assert!(w >= MIN_WIDTH as u32);
        assert_eq!(h as f32, 2.0 * PAD + 3.0 * ROW + 2.0 * SEPARATOR);
        m.hover = Some(0);
        let pm = m.render(&mut fonts);
        assert_eq!((pm.width(), pm.height()), (w, h));
        // Hovered items share the same selection color as the sidebar.
        let p = pm.pixmap().pixel(w - 12, (PAD + 3.0) as u32).unwrap();
        assert_eq!(
            [p.red(), p.green(), p.blue(), p.alpha()],
            theme().selected()
        );
    }
}
