//! All coordinates are unscaled screen pixels. Right and bottom are exclusive.
use tiny_skia::IntRect;

pub type Point = (i32, i32);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub fn from_frame((x, y, w, h): (i32, i32, u32, u32)) -> Self {
        Self::new(x, y, w as i32, h as i32)
    }

    pub fn right(self) -> i32 {
        self.x + self.w
    }
    pub fn bottom(self) -> i32 {
        self.y + self.h
    }

    pub fn contains(self, (x, y): Point) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }

    pub fn clip(self, bounds: Self) -> Option<Self> {
        let x = self.x.max(bounds.x);
        let y = self.y.max(bounds.y);
        let w = self.right().min(bounds.right()) - x;
        let h = self.bottom().min(bounds.bottom()) - y;
        (w > 0 && h > 0).then_some(Self::new(x, y, w, h))
    }

    pub fn initial(self) -> Self {
        let w = (self.w * 9 / 16).max(1);
        let h = (self.h * 8 / 15).max(1);
        Self::new(self.x + (self.w - w) / 2, self.y + self.h * 3 / 20, w, h)
    }

    pub fn offset(self, dx: i32, dy: i32, bounds: Self) -> Self {
        Self {
            x: (self.x + dx).clamp(bounds.x, bounds.right() - self.w),
            y: (self.y + dy).clamp(bounds.y, bounds.bottom() - self.h),
            ..self
        }
    }

    pub fn pixels(self) -> Option<IntRect> {
        IntRect::from_xywh(
            self.x,
            self.y,
            self.w.try_into().ok()?,
            self.h.try_into().ok()?,
        )
    }

    pub fn handles(self) -> [Point; 8] {
        let (x, m, r) = (self.x, self.x + self.w / 2, self.right());
        let (y, c, b) = (self.y, self.y + self.h / 2, self.bottom());
        [
            (x, y),
            (m, y),
            (r, y),
            (x, c),
            (r, c),
            (x, b),
            (m, b),
            (r, b),
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    Move(Point, Rect),
    Resize {
        original: Rect,
        fixed_x: Option<i32>,
        fixed_y: Option<i32>,
    },
    Draw(Point),
}

impl Drag {
    pub fn start(rect: Option<Rect>, p: Point, margin: i32) -> Self {
        let Some(r) = rect else { return Self::Draw(p) };
        let (x, y) = p;
        let edge = |v: i32, a: i32, b: i32| {
            let (l, r) = ((v - a).abs(), (v - b).abs());
            (l.min(r) <= margin).then_some(if l <= r { b } else { a })
        };
        if x >= r.x - margin
            && x <= r.right() + margin
            && y >= r.y - margin
            && y <= r.bottom() + margin
        {
            let fixed_x = edge(x, r.x, r.right());
            let fixed_y = edge(y, r.y, r.bottom());
            if fixed_x.is_some() || fixed_y.is_some() {
                Self::Resize {
                    original: r,
                    fixed_x,
                    fixed_y,
                }
            } else {
                Self::Move(p, r)
            }
        } else {
            Self::Draw(p)
        }
    }

    pub fn update(self, (x, y): Point, bounds: Rect) -> Rect {
        let x = x.clamp(bounds.x, bounds.right());
        let y = y.clamp(bounds.y, bounds.bottom());
        let span = |from: i32, to: i32| (from.min(to), (from - to).abs());
        match self {
            Self::Move((a, b), r) => r.offset(x - a, y - b, bounds),
            Self::Draw((a, b)) => {
                let (x, w) = span(a, x);
                let (y, h) = span(b, y);
                Rect::new(x, y, w, h)
            }
            Self::Resize {
                original: r,
                fixed_x,
                fixed_y,
            } => {
                let (x, w) = fixed_x.map_or((r.x, r.w), |a| span(a, x));
                let (y, h) = fixed_y.map_or((r.y, r.h), |b| span(b, y));
                Rect::new(x, y, w, h)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SCREEN: Rect = Rect {
        x: 0,
        y: 0,
        w: 800,
        h: 600,
    };
    #[test]
    fn reversed_drag_clamps_to_the_screen() {
        let drag = Drag::start(None, (530, 200), 6);
        assert_eq!(drag.update((-50, 700), SCREEN), Rect::new(0, 200, 530, 400));
        assert_eq!(drag.update((530, 199), SCREEN).pixels(), None);
    }

    #[test]
    fn moves_and_all_eight_handles_keep_opposite_edges_fixed() {
        let r = Rect::new(10, 20, 120, 100);
        for (x, y) in r.handles() {
            let drag = Drag::start(Some(r), (x, y), 7);
            assert_eq!(drag.update((x, y), SCREEN), r);
            let area = drag.update((x + 4, y + 3), SCREEN);
            assert_eq!(area.x, if x == r.x { 14 } else { 10 });
            assert_eq!(area.y, if y == r.y { 23 } else { 20 });
            assert_eq!(area.right(), if x == r.right() { 134 } else { 130 });
            assert_eq!(area.bottom(), if y == r.bottom() { 123 } else { 120 });
        }
        let drag = Drag::start(Some(r), (50, 60), 6);
        assert_eq!(
            drag.update((900, 700), SCREEN),
            Rect::new(680, 500, 120, 100)
        );
        assert_eq!(
            Drag::start(Some(r), (11, 50), 6).update((150, 40), SCREEN),
            Rect::new(130, 20, 20, 100)
        );
    }
}
