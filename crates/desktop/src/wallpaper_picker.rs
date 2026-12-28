//! Monitor-local wallpaper popover. Geometry is shared by drawing, hit
//! testing and keyboard traversal, including both optional local files.
use mimshel_core::{
    i18n::{Language, t},
    input::Key,
    theme::current as theme,
    wallpaper,
};
use mimshel_render::Canvas;
use mimshel_text::{Fonts, Style};
use mimshel_widgets::{
    shape::{paint, rounded},
    wallpapers::{Card, Rect},
};
use std::collections::HashMap;
use tiny_skia::{FillRule, Pixmap, Stroke, Transform};

pub const THUMB_W: f32 = 200.;
pub const THUMB_H: f32 = 125.;
const PAD: f32 = 20.;
const GAP: f32 = 15.;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tile {
    Wallpaper(usize),
    Photo,
    Movie,
    Catalog,
    Toggle,
    Settings,
    Close,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PickerResult {
    Nothing,
    Redraw,
    Apply(String),
    PickFile(bool),
    Catalog,
    Toggle,
    Settings,
    Close,
}

pub struct WallpaperPicker {
    lang: Language,
    values: Vec<String>,
    current: String,
    play: bool,
    external: bool,
    thumbs: HashMap<String, Pixmap>,
    hover: Option<Tile>,
    focus: Option<Tile>,
    width: f32,
    height: f32,
}

impl WallpaperPicker {
    pub fn new(
        lang: Language,
        values: Vec<String>,
        current: &str,
        play: bool,
        external: bool,
        available: (u32, u32),
    ) -> Self {
        let width = (available.0.saturating_sub(24) as f32).clamp(340., 666.);
        let height = ((width - 2. * PAD - 2. * GAP) / 3. * 1.2 + 236.)
            .min(available.1.saturating_sub(22) as f32)
            .max(344.);
        Self {
            lang,
            values: if values.is_empty() {
                wallpaper::gallery(current, "", "")
            } else {
                values
            },
            current: current.into(),
            play,
            external,
            thumbs: HashMap::new(),
            hover: None,
            focus: None,
            width: width.floor(),
            height: height.floor(),
        }
    }

    pub fn set_current(&mut self, value: &str, play: bool, external: bool) {
        self.current = value.to_owned();
        self.play = play;
        self.external = external;
        if self.focus == Some(Tile::Toggle) && !self.toggle_visible() {
            self.focus = None;
        }
    }
    pub fn values(&self) -> Vec<String> {
        self.values.clone()
    }
    pub fn set_thumb(&mut self, value: String, image: Pixmap) {
        if self.values.contains(&value) {
            self.thumbs.insert(value, image);
        }
    }
    pub fn size(&self) -> (u32, u32) {
        (self.width as u32, self.height as u32)
    }
    fn toggle_visible(&self) -> bool {
        !self.external && wallpaper::live(&self.current)
    }
    fn split(&self) -> usize {
        self.values
            .iter()
            .take_while(|v| wallpaper::live(v))
            .count()
    }
    fn row_height(&self) -> f32 {
        (self.height - 106.) * 0.5
    }
    fn layout(&self) -> Vec<(Tile, Rect)> {
        let mut tiles = Vec::new();
        let split = self.split();
        let (w, h) = (self.width, self.height);
        for (row, start, end, add) in [
            (0, 0, split, Tile::Movie),
            (1, split, self.values.len(), Tile::Photo),
        ] {
            let y = 53. + row as f32 * self.row_height();
            let tw = (w - PAD * 2. + GAP) / (end - start).max(1) as f32 - GAP;
            let th = (self.row_height() - 65.).min(tw * 0.65);
            for i in start..end {
                let x = PAD + (i - start) as f32 * (tw + GAP);
                tiles.push((Tile::Wallpaper(i), (x, y + 34., tw, th + 25.)));
            }
            if row == 0 {
                tiles.push((Tile::Catalog, (w - PAD - 186., y, 90., 24.)));
            }
            tiles.push((add, (w - PAD - 88., y, 88., 24.)));
        }
        tiles.push((
            Tile::Settings,
            (PAD, h - 43., (w - 2. * PAD - 118.).min(196.), 29.),
        ));
        if self.toggle_visible() {
            tiles.push((Tile::Toggle, (w - PAD - 112., h - 43., 112., 29.)));
        }
        tiles.push((Tile::Close, (w - PAD - 27., 12., 27., 27.)));
        tiles
    }
    fn hit(&self, x: f32, y: f32) -> Option<Tile> {
        self.layout()
            .into_iter()
            .find(|(_, (a, b, w, h))| x >= *a && y >= *b && x < a + w && y < b + h)
            .map(|p| p.0)
    }
    pub fn motion(&mut self, x: f32, y: f32) -> bool {
        let next = self.hit(x, y);
        let changed = next != self.hover || self.focus.is_some();
        self.hover = next;
        self.focus = None;
        changed
    }
    fn action(&self, tile: Option<Tile>) -> PickerResult {
        match tile {
            Some(Tile::Wallpaper(i)) => PickerResult::Apply(self.values[i].clone()),
            Some(Tile::Movie) => PickerResult::PickFile(true),
            Some(Tile::Photo) => PickerResult::PickFile(false),
            Some(Tile::Catalog) => PickerResult::Catalog,
            Some(Tile::Toggle) => PickerResult::Toggle,
            Some(Tile::Settings) => PickerResult::Settings,
            Some(Tile::Close) => PickerResult::Close,
            None => PickerResult::Nothing,
        }
    }
    pub fn click(&self, x: f32, y: f32) -> PickerResult {
        if x < 0. || y < 0. || x >= self.width || y >= self.height {
            return PickerResult::Close;
        }
        self.action(self.hit(x, y))
    }
    pub fn key(&mut self, key: Key) -> PickerResult {
        let tiles = self.layout();
        let current = self
            .values
            .iter()
            .position(|v| v == &self.current)
            .unwrap_or_default();
        let selected = self
            .focus
            .or(self.hover)
            .unwrap_or(Tile::Wallpaper(current));
        let index = tiles
            .iter()
            .position(|p| p.0 == selected)
            .unwrap_or_default();
        let split = self.split();
        let n = self.values.len();
        let next = match key {
            Key::Escape => return PickerResult::Close,
            Key::Return | Key::Char(' ') => return self.action(Some(selected)),
            Key::Tab => tiles[(index + 1) % tiles.len()].0,
            Key::Home => Tile::Wallpaper(0),
            Key::End => Tile::Wallpaper(n - 1),
            Key::Right | Key::Left | Key::Up | Key::Down => {
                let i = if let Tile::Wallpaper(i) = selected {
                    i
                } else {
                    current
                };
                Tile::Wallpaper(match key {
                    Key::Left => (i + n - 1) % n,
                    Key::Right => (i + 1) % n,
                    _ if split == 0 || split == n => i,
                    _ if i < split => (i + split).min(n - 1),
                    _ => (i - split).min(split - 1),
                })
            }
            _ => return PickerResult::Nothing,
        };
        self.focus = Some(next);
        self.hover = None;
        PickerResult::Redraw
    }

    pub fn render(&self, fonts: &mut Fonts) -> Canvas {
        let (w, h) = self.size();
        let mut pm = Canvas::new(w, h).expect("positive popover size");
        let (w, h) = (self.width, self.height);
        let th = theme();
        let id = Transform::identity();
        let style = |size, weight, color| Style {
            size,
            weight,
            color,
        };
        if let Some(frame) = rounded(0.6, 0.6, w - 1.2, h - 1.2, 17.) {
            pm.fill_path(&frame, &paint(th.popup()), FillRule::Winding, id, None);
            pm.stroke_path(
                &frame,
                &paint(th.line()),
                &Stroke {
                    width: 1.2,
                    ..Default::default()
                },
                id,
                None,
            );
        }
        fonts.draw(
            &mut pm,
            t(self.lang, "wallpaper.title"),
            &style(19., 700, th.text()),
            PAD,
            13.,
            Some(w - 68.),
        );
        for (i, key) in ["wallpaper.live", "wallpaper.stills"].iter().enumerate() {
            fonts.draw(
                &mut pm,
                t(self.lang, key),
                &style(14., 600, th.text()),
                PAD,
                56. + i as f32 * self.row_height(),
                Some(w - if i == 0 { 232. } else { 145. }),
            );
        }
        for (tile, (x, y, tw, thum)) in self.layout() {
            let hot = self.hover == Some(tile) || self.focus == Some(tile);
            let text = match tile {
                Tile::Wallpaper(i) => {
                    let value = &self.values[i];
                    Card {
                        label: &wallpaper::label(self.lang, value),
                        thumbnail: self.thumbs.get(value),
                        live: wallpaper::live(value),
                        selected: !self.external && self.current == *value,
                        hover: hot,
                    }
                    .draw(&mut pm, fonts, (x, y, tw, thum - 25.));
                    continue;
                }
                Tile::Photo => t(self.lang, "wallpaper.picture"),
                Tile::Movie => t(self.lang, "wallpaper.movie"),
                Tile::Catalog => t(self.lang, "wallpaper.catalog"),
                Tile::Settings => t(self.lang, "wallpaper.settings"),
                Tile::Toggle => t(
                    self.lang,
                    if self.play {
                        "wallpaper.pause"
                    } else {
                        "wallpaper.play"
                    },
                ),
                Tile::Close => "×",
            };
            let close = tile == Tile::Close;
            if let Some(path) = rounded(x, y, tw, thum, if close { 14. } else { 7. }) {
                pm.fill_path(
                    &path,
                    &paint(if hot { th.selected() } else { th.hover() }),
                    FillRule::Winding,
                    id,
                    None,
                );
                if self.focus == Some(tile) {
                    pm.stroke_path(
                        &path,
                        &paint(th.accent),
                        &Stroke {
                            width: 1.6,
                            ..Default::default()
                        },
                        id,
                        None,
                    );
                }
            }
            let s = style(
                if close { 21. } else { 13. },
                if close { 400 } else { 500 },
                th.text(),
            );
            let avail = tw - 8.;
            let len = fonts.measure(text, &s).min(avail);
            fonts.draw(
                &mut pm,
                text,
                &s,
                x + (tw - len) * 0.5,
                y + (thum - s.line_height()) * 0.5,
                Some(avail),
            );
        }
        if self.external {
            let s = style(12., 500, th.muted());
            let text = t(self.lang, "wallpaper.external_active");
            let len = fonts.measure(text, &s).min(w - 249.);
            fonts.draw(&mut pm, text, &s, w - PAD - len, h - 36., Some(len + 1.));
        }
        pm
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn picker() -> WallpaperPicker {
        WallpaperPicker::new(
            Language::Ru,
            wallpaper::gallery("space", "/tmp/x.jpg", "/tmp/a.mp4"),
            "space",
            true,
            false,
            (640, 440),
        )
    }
    #[test]
    fn all_controls_fit_and_have_matching_targets() {
        let mut p = picker();
        p.set_current("live:meteor", true, false);
        for (tile, (x, y, w, h)) in p.layout() {
            assert!(x >= 0. && y >= 0. && x + w <= p.width && y + h <= p.height);
            assert_eq!(p.click(x + w / 2., y + h / 2.), p.action(Some(tile)));
        }
        assert_eq!(p.click(-1., 0.), PickerResult::Close);
        assert_eq!(p.key(Key::Escape), PickerResult::Close);
        assert_eq!(p.key(Key::Right), PickerResult::Redraw);
        assert_eq!(
            p.key(Key::Return),
            PickerResult::Apply("live:lagoon".into())
        );
        p.key(Key::Down);
        assert_eq!(p.key(Key::Return), PickerResult::Apply("waves".into()));
        p.key(Key::End);
        p.key(Key::Tab);
        assert_eq!(p.key(Key::Return), PickerResult::PickFile(false));
        p.key(Key::Home);
        for _ in 0..p.split() {
            p.key(Key::Tab);
        }
        assert_eq!(p.key(Key::Return), PickerResult::Catalog);
    }
}
