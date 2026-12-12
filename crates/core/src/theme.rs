//! Shared drawing roles for native shell surfaces. Applied on each UI thread.
use crate::config::Config;
use std::cell::Cell;

pub type Rgba = [u8; 4];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub light: bool,
    pub compact: bool,
    pub motion: bool,
    pub accent: Rgba,
}

thread_local! {
    static ACTIVE: Cell<Theme> = const { Cell::new(Theme{light:false,compact:false,motion:true,accent:[40,119,224,255]}) };
}

pub fn apply(c: &Config) {
    ACTIVE.set(Theme {
        light: c.appearance == "light",
        compact: c.density == "compact",
        motion: c.motion,
        accent: accent_color(&c.accent),
    })
}
/// Use the same colors for the shell and the settings palette.
pub fn accent_color(name: &str) -> Rgba {
    match name {
        "violet" => [134, 82, 218, 255],
        "teal" => [0, 137, 123, 255],
        "amber" => [182, 103, 10, 255],
        _ => [40, 119, 224, 255],
    }
}

pub fn current() -> Theme {
    ACTIVE.get()
}
pub fn alpha(mut color: Rgba, a: u8) -> Rgba {
    color[3] = a;
    color
}
pub fn mix(a: Rgba, b: Rgba, percent: u16) -> Rgba {
    let p = percent.min(100);
    std::array::from_fn(|i| ((u16::from(a[i]) * (100 - p) + u16::from(b[i]) * p) / 100) as u8)
}
impl Theme {
    fn either(self, dark: Rgba, light: Rgba) -> Rgba {
        if self.light { light } else { dark }
    }
    pub fn bg(self) -> Rgba {
        self.either([31, 33, 38, 255], [253, 253, 255, 255])
    }
    pub fn panel(self) -> Rgba {
        self.either([37, 40, 47, 255], [240, 244, 249, 255])
    }
    pub fn toolbar(self) -> Rgba {
        self.either([41, 45, 53, 255], [232, 237, 245, 255])
    }
    pub fn popup(self) -> Rgba {
        alpha(self.toolbar(), 245)
    }
    pub fn text(self) -> Rgba {
        self.either([242, 244, 249, 255], [30, 38, 52, 255])
    }
    pub fn muted(self) -> Rgba {
        self.either([173, 184, 201, 255], [79, 94, 115, 255])
    }
    pub fn line(self) -> Rgba {
        alpha(self.text(), 29)
    }
    pub fn hover(self) -> Rgba {
        alpha(self.text(), 19)
    }
    pub fn selected(self) -> Rgba {
        mix(self.panel(), self.accent, if self.light { 18 } else { 31 })
    }
    pub fn link(self) -> Rgba {
        mix(self.accent, self.text(), if self.light { 28 } else { 53 })
    }
    pub fn error(self) -> Rgba {
        self.either([255, 174, 160, 255], [153, 39, 34, 255])
    }
    pub fn off(self) -> Rgba {
        alpha(self.text(), 81)
    }
    pub fn selection(self) -> Rgba {
        alpha(self.accent, 98)
    }
    pub fn density(self, regular: f32, compact: f32) -> f32 {
        if self.compact { compact } else { regular }
    }
}
