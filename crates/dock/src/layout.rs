//! Где что стоит в окне дока. Окно — во всю ширину экрана у нижнего края;
//! выше полосы дока — место для увеличенных значков и подписи.
//!
//! Увеличение как на Mac: значок под указателем растёт до `zoom`, соседние —
//! меньше, плавно сходя на нет примерно через три значка; полоса дока при
//! этом становится шире.

use crate::{Dock, Rect};

/// Отступ полосы от краёв значков по бокам.
pub(crate) const PAD_X: f32 = 8.0;
/// Промежуток между значками.
pub(crate) const GAP: f32 = 8.0;
/// Ширина разделителя между закреплёнными и остальными.
pub(crate) const SEPARATOR: f32 = 16.0;
/// Поля полосы над значками и под ними (снизу — место для точки).
pub(crate) const PAD_TOP: f32 = 8.0;
pub(crate) const PAD_BOTTOM: f32 = 12.0;
/// Зазор между полосой и краем экрана.
pub(crate) const MARGIN: f32 = 4.0;
/// Место над увеличенными значками для подписи.
pub(crate) const TOOLTIP_ROOM: f32 = 44.0;
/// Высота полоски у нижнего края, где спрятанный док выезжает. На настоящем
/// экране мышь упирается в край и хватило бы 1 пикселя; в окне виртуальной
/// машины мышь край не держит — уходит из окна, не дойдя до нижней строки.
pub const REVEAL: u32 = 8;
/// На сколько значков в стороны распространяется увеличение.
const REACH: f32 = 3.0;
const MIN_STEP: f32 = 24.0 + GAP;
pub(crate) const ARROW: f32 = 24.0;

/// A slice of applications, never including the trash. The full item list
/// and the saved order stay intact when scrolling or dragging.
pub(crate) struct Page {
    pub start: usize,
    pub end: usize,
    pub total: usize,
    step: f32,
}

impl Page {
    pub fn paged(&self) -> bool {
        self.end - self.start < self.total
    }

    fn inset(&self) -> f32 {
        PAD_X + if self.paged() { ARROW } else { 0.0 }
    }
}

/// Значок на своём месте.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Slot {
    pub item: usize,
    /// Левый край места значка и его ширина (с промежутками).
    pub x: f32,
    pub w: f32,
    /// Размер иконки.
    pub size: f32,
    /// Перед значком — разделитель (между закреплёнными и остальными).
    pub separator_before: bool,
}

impl Slot {
    pub fn center(&self) -> f32 {
        self.x + self.w / 2.0
    }
}

impl Dock {
    pub(crate) fn page(&self) -> Page {
        let n = self.items.len();
        let trash = usize::from(self.trash.is_some());
        let total = n - trash;
        let requested = self.look.icon as f32 + GAP;
        let min = MIN_STEP.min(requested);
        let separators = self.items.iter().filter(|i| i.separator_before).count();
        let mut room = self.screen_w - 2.0 * PAD_X - separators as f32 * SEPARATOR;
        let count = if n as f32 * min > room && total > 1 {
            room -= 2.0 * ARROW;
            ((room / min) as usize)
                .saturating_sub(trash)
                .max(1)
                .min(total)
        } else {
            total
        };
        let step = (room / (count + trash).max(1) as f32)
            .floor()
            .clamp(1.0, requested);
        let start = self.first.min(total - count);
        Page {
            start,
            end: start + count,
            total,
            step,
        }
    }

    pub(crate) fn limit_page(&self, order: &mut Vec<(usize, bool)>) -> usize {
        let page = self.page();
        if page.paged() {
            let mut k = 0;
            order.retain(|&(i, _)| {
                let keep = self.items[i].key == crate::TRASH || (page.start..page.end).contains(&k);
                k += 1;
                keep
            });
        }
        page.start
    }

    /// Wheel over the dock or click on a side arrow. Never interpret a
    /// page change as a press on the item that moved under the pointer.
    pub fn scroll(&mut self, x: f32, y: f32, button: u8) -> bool {
        let page = self.page();
        if !page.paged() || self.dragging() {
            return false;
        }
        let count = page.end - page.start;
        let next = match button {
            4 | 6 => self.first.saturating_sub(1),
            5 | 7 => (self.first + 1).min(page.total - count),
            1 => {
                let bottom = self.bar_bottom(self.window_height() as f32, 0.0);
                if y < bottom - self.bar_height() || y > bottom {
                    return false;
                }
                let (_, left, width) = self.slots_at(self.pointer);
                if x < left + page.inset() {
                    self.first.saturating_sub(count)
                } else if x >= left + width - page.inset() {
                    (self.first + count).min(page.total - count)
                } else {
                    return false;
                }
            }
            _ => return false,
        };
        self.first = next;
        true
    }

    pub(crate) fn icon(&self) -> f32 {
        (self.page().step - GAP).max(1.0)
    }

    pub(crate) fn bar_height(&self) -> f32 {
        self.icon() + PAD_TOP + PAD_BOTTOM
    }

    /// Высота окна дока.
    pub fn window_height(&self) -> u32 {
        // Keep the native window stable as applications appear and disappear.
        let icon = self.look.icon as f32;
        (MARGIN + PAD_TOP + PAD_BOTTOM + icon * self.look.zoom.max(1.0) + TOOLTIP_ROOM + icon * 0.5)
            .ceil() as u32
    }

    /// Самый большой размер иконки (при увеличении) — в нём иконки и хранятся.
    pub fn max_icon(&self) -> u32 {
        (self.look.icon as f32 * self.look.zoom.max(1.0)).ceil() as u32
    }

    /// Места значков и полоса дока `(x, ширина)` при указателе `pointer`.
    pub(crate) fn slots_at(&self, pointer: Option<f32>) -> (Vec<Slot>, f32, f32) {
        let (mut order, _) = self.arrangement();
        self.limit_page(&mut order);
        // Сначала без увеличения: где центры значков.
        let plain = self.lay_out(&order, &vec![1.0; order.len()]);
        let Some(px) = pointer.filter(|_| self.look.zoom > 1.0 && plain.2 < self.screen_w) else {
            return plain;
        };
        let base = self.page().step;
        let mut scales: Vec<f32> = plain
            .0
            .iter()
            .map(|s| {
                let d = (px - s.center()).abs() / base;
                if d >= REACH {
                    1.0
                } else {
                    let f = (1.0 + (std::f32::consts::PI * d / REACH).cos()) / 2.0;
                    1.0 + (self.look.zoom - 1.0) * f
                }
            })
            .collect();
        // Reduce only the extra magnification, preserving item hit boxes
        // and the unzoomed positions used during drag.
        let extra = scales.iter().map(|s| (s - 1.0) * base).sum::<f32>();
        let room = self.screen_w - plain.2;
        if extra > room {
            for scale in &mut scales {
                *scale = 1.0 + (*scale - 1.0) * room / extra;
            }
        }
        self.lay_out(&order, &scales)
    }

    /// Значки `order` (номер и разделитель перед ним) с увеличениями `scales`.
    pub(crate) fn lay_out(&self, order: &[(usize, bool)], scales: &[f32]) -> (Vec<Slot>, f32, f32) {
        let page = self.page();
        let base = page.step;
        let width: f32 = order
            .iter()
            .zip(scales)
            .map(|(&(_, sep), s)| base * s + if sep { SEPARATOR } else { 0.0 })
            .sum::<f32>()
            + page.inset() * 2.0;
        let bar_x = ((self.screen_w - width) / 2.0).round().max(0.0);
        let mut x = bar_x + page.inset();
        let mut slots = Vec::with_capacity(order.len());
        for (&(i, sep), s) in order.iter().zip(scales) {
            if sep {
                x += SEPARATOR;
            }
            slots.push(Slot {
                item: i,
                x,
                w: base * s,
                size: (base - GAP).max(1.0) * s,
                separator_before: sep,
            });
            x += base * s;
        }
        (slots, bar_x, width)
    }

    /// Низ полосы дока в окне высотой `h` (с учётом того, насколько спрятан).
    pub(crate) fn bar_bottom(&self, h: f32, hidden: f32) -> f32 {
        h - MARGIN + hidden * (self.bar_height() + MARGIN)
    }

    /// Где полоса дока на экране, когда он виден и не увеличен (для решения
    /// о скрытии и резерва места).
    pub fn bar_rect(&self, screen_h: u32) -> Rect {
        let (_, x, w) = self.slots_at(None);
        let h = self.bar_height();
        Rect {
            x: x as i32,
            y: (screen_h as f32 - MARGIN - h) as i32,
            w: w as u32,
            h: h as u32,
        }
    }

    /// Значок под точкой окна `(x, y)`.
    pub fn item_at(&self, x: f32, y: f32) -> Option<usize> {
        let h = self.window_height() as f32;
        let bottom = self.bar_bottom(h, 0.0);
        let (slots, ..) = self.slots_at(self.pointer);
        slots
            .iter()
            .find(|s| {
                x >= s.x
                    && x < s.x + s.w
                    && y <= bottom
                    && y >= bottom - PAD_BOTTOM - s.size - PAD_TOP
            })
            .map(|s| s.item)
    }

    /// Середина значка `index` и верх его иконки (в координатах окна, при
    /// нынешнем увеличении) — над ним открывается меню.
    pub fn anchor(&self, index: usize, hidden: f32) -> Option<(f32, f32)> {
        let h = self.window_height() as f32;
        let bottom = self.bar_bottom(h, hidden);
        let (slots, ..) = self.slots_at(self.pointer);
        let s = slots.iter().find(|s| s.item == index)?;
        Some((s.center(), bottom - PAD_BOTTOM - s.size))
    }

    /// Где окно принимает клики (в координатах окна). Спрятан — полоска [`REVEAL`]
    /// у края экрана, чтобы док выехал, когда к ней подведут указатель.
    pub fn input_rects(&self, hidden: f32) -> Vec<(i32, i32, u32, u32)> {
        let h = self.window_height() as f32;
        let (slots, x, w) = self.slots_at(self.pointer);
        if hidden >= 1.0 {
            return vec![(x as i32, h as i32 - REVEAL as i32, w as u32, REVEAL)];
        }
        let bottom = self.bar_bottom(h, hidden);
        let tallest = slots.iter().map(|s| s.size).fold(self.icon(), f32::max);
        let top = if self.pointer.is_some() {
            bottom - PAD_BOTTOM - tallest - PAD_TOP
        } else {
            bottom - self.bar_height()
        };
        vec![(x as i32, top as i32, w as u32, (h - top).ceil() as u32)]
    }
}

#[cfg(test)]
mod tests {
    use crate::tests::{LOOK, app, dock, window};
    use crate::{Dock, TRASH};

    fn crowded(count: usize, width: u32) -> Dock {
        let pins: Vec<_> = (0..count).map(|i| format!("lab{i}")).collect();
        let apps = pins.iter().map(|id| app(id, id)).collect();
        let mut d = Dock::new(LOOK, apps, pins, width);
        d.set_trash(false);
        d
    }

    #[test]
    fn fits_screen_with_zoom_and_separators() {
        let mut d = crowded(20, 1024);
        let height = d.window_height();
        d.look.zoom = 3.0;
        d.set_windows(vec![(window(42, "lab", "lab"), None)]);
        let (plain, ..) = d.slots_at(None);
        assert_eq!(plain.len(), 22);
        for s in &plain {
            d.set_pointer(Some(s.center()));
            let (slots, left, width) = d.slots_at(d.pointer);
            assert!(left >= 0.0 && left + width <= 1024.01);
            assert!(slots.iter().all(|s| s.size >= 24.0 && s.x + s.w <= 1024.01));
            assert_eq!(
                d.item_at(s.center(), d.window_height() as f32 - 24.0),
                Some(s.item)
            );
        }
        d.look = LOOK;
        d.set_screen_width(1920);
        assert_eq!(d.window_height(), height);
        assert_eq!(d.slots_at(None).0[0].size, LOOK.icon as f32);
    }

    #[test]
    fn page_navigation_keeps_trash_and_global_pin_order() {
        let mut d = crowded(40, 640);
        let y = d.window_height() as f32 - 22.0;
        let pins = d.pinned.clone();
        let (_, x, w) = d.slots_at(None);
        assert!(d.scroll(x + w - 12.0, y, 1));
        let (slots, ..) = d.slots_at(None);
        let offset = slots[0].item;
        assert!(offset > 0);
        assert_eq!(d.items[slots.last().unwrap().item].key, TRASH);
        d.start_drag(offset, slots[0].center(), y);
        d.drag_to(slots[2].center() + 1.0, y);
        d.drop_drag();
        let mut expected = pins;
        expected[offset..=offset + 2].rotate_left(1);
        assert_eq!(d.pinned, expected);
        for _ in 0..50 {
            d.scroll(300.0, y, 5);
        }
        assert_eq!(d.page().end, 40);
        d.set_screen_width(2600);
        assert_eq!(d.page().start, 0);
        assert!(!d.scroll(300.0, y, 4));
    }

    #[test]
    fn centered_and_zoom_grows_neighbours_less() {
        let d = dock();
        let (slots, x, w) = d.slots_at(None);
        assert_eq!(slots.len(), 3);
        assert!((x + w / 2.0 - 800.0).abs() <= 1.0);
        assert!(slots.iter().all(|s| s.size == 48.0));

        let (zoomed, _, wz) = d.slots_at(Some(slots[1].center()));
        assert!((zoomed[1].size - 48.0 * 1.4).abs() < 0.5);
        assert!(zoomed[0].size > 48.0 && zoomed[0].size < zoomed[1].size);
        assert!(wz > w, "полоса шире при увеличении");
    }

    #[test]
    fn hit_testing_and_input() {
        let mut d = dock();
        let h = d.window_height() as f32;
        let (slots, ..) = d.slots_at(None);
        let y = h - 4.0 - 12.0 - 10.0; // над точкой, внутри значка
        assert_eq!(d.item_at(slots[2].center(), y), Some(2));
        assert_eq!(d.item_at(slots[2].center(), 5.0), None);
        assert_eq!(d.item_at(10.0, y), None);

        let plain = d.input_rects(0.0);
        d.set_pointer(Some(slots[1].center()));
        let hovered = d.input_rects(0.0);
        assert!(
            hovered[0].1 < plain[0].1,
            "при наведении — выше, под увеличенные значки"
        );
        let hidden = d.input_rects(1.0);
        assert_eq!(hidden[0].3, super::REVEAL);
    }
}
