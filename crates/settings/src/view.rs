//! The settings window's picture and its input: a sidebar of pages on the
//! left, the chosen page on the right — rows in rounded boxes, each with a
//! popup button, a switch, a slider or a text field, as in macOS System
//! Settings. Everything in points; the window glue turns clicks into
//! [`Action`]s here and writes the settings.

mod appearance;
pub mod catalog;
mod diagnostics;
mod editor;
use editor::After;
pub mod history;
mod keyboard;
mod navigation;
pub mod programs;
mod shortcuts;
mod symbols;
mod trackpad;
mod wallpaper;

use mimshel_core::theme::{alpha, current as theme};
use std::collections::HashMap;

use mimshel_core::i18n::{Language, t};
use mimshel_core::input::{Key, KeyPress};
use mimshel_icons::Icons;
use mimshel_render::Canvas;
use mimshel_text::{Fonts, Style};
use mimshel_widgets::shape::{circle, paint, rounded};
use mimshel_widgets::{Edit, TextField};
use tiny_skia::{Color, PathBuilder, Pixmap, Stroke, Transform};

use crate::model::{Control, Env, Page, PageKind, Row, pages};

/// The window's size when it opens, and the smallest it can get.
pub const SIZE: (u32, u32) = (820, 580);
pub const MIN_SIZE: (u32, u32) = (680, 440);

const SIDEBAR_W: f32 = 230.0;
const SIDE_PAD: f32 = 10.0;
const SIDE_HEADER: f32 = 26.0;
const PAD: f32 = 24.0;
const TITLE_H: f32 = 58.0;
const HINT_H: f32 = 16.0;
const GROUP_GAP: f32 = 14.0;
const GROUP_TITLE_H: f32 = 26.0;
const CONTROL_H: f32 = 28.0;
const SWITCH_W: f32 = 38.0;
const SWITCH_H: f32 = 22.0;
const SLIDER_W: f32 = 180.0;
const FIELD_W: f32 = 240.0;
const OPTION_H: f32 = 26.0;
const THUMB: (u32, u32) = (168, 105);
const SCROLL_STEP: f32 = 48.0;

const KNOB: [u8; 4] = [0xf5, 0xf5, 0xf7, 0xff];

const fn style(size: f32, color: [u8; 4], weight: u16) -> Style {
    Style {
        size,
        color,
        weight,
    }
}
fn text_style() -> Style {
    style(13.5, theme().text(), 400)
}
fn text_sel_style() -> Style {
    style(13.5, theme().text(), 600)
}
fn small_style() -> Style {
    style(12.0, theme().muted(), 400)
}
fn header_style() -> Style {
    style(12.0, theme().muted(), 600)
}
fn title_style() -> Style {
    style(22.0, theme().text(), 700)
}
fn value_style() -> Style {
    style(13.0, theme().muted(), 400)
}
fn status_style() -> Style {
    style(12.0, theme().muted(), 400)
}

/// What a click or a key asks the window to do.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Conditional(Vec<history::Change>),
    Copy(String),
    Paste(u64),
    CheckHealth,
    FixHealth,
    ReadShortcuts,
    Rebind(
        mimshel_core::shortcuts::Binding,
        mimshel_core::shortcuts::Chord,
    ),
    Nothing,
    Redraw,
    /// Write `key = value` (as `mimshel set` takes it) and apply it.
    Set(String, String),
    /// Ask for a picture file for the wallpaper.
    PickWallpaper,
    PickVideo,
    Catalog,
    /// Run another program's settings window.
    Open(Vec<String>),
    /// Keep the display settings just tried, or go back to the old ones.
    Keep,
    Revert,
    Close,
}

/// A place in the window that reacts to the pointer.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Hit {
    Favorite(usize, usize),
    Undo,
    Defaults,
    ResetYes,
    ResetNo,
    SaveEdit,
    DiscardEdit,
    CancelEdit,
    PadTab(usize),
    PadFingers(u32),
    PadTest,
    ResetPadTest,
    Replay,
    Preview(usize),
    Health(diagnostics::Target),
    Shortcut(shortcuts::Target),
    Find,
    Clear,
    Page(usize),
    /// The control of a row (index into the page's rows, in order).
    Control(usize),
    Number(usize),
    /// A visible option in a group of direct choices.
    Inline(usize, usize),
    /// An option of the open popup.
    Option(usize),
    Wallpaper(usize),
    Pick,
    PickVideo,
    Catalog,
    WallOption(&'static str),
    VideoOptions,
    DesktopSettings,
    Open,
    /// The buttons of «Keep these display settings?».
    Keep,
    Revert,
}

/// A rectangle `(x, y, w, h)` in window points.
type Rect = (f32, f32, f32, f32);

fn inside((x, y, w, h): Rect, px: f32, py: f32) -> bool {
    px >= x && px < x + w && py >= y && py < y + h
}

pub struct SettingsView {
    lang: Language,
    values: HashMap<String, String>,
    env: Env,
    pages: Vec<Page>,
    diagnostics: diagnostics::State,
    shortcuts: shortcuts::Editor,
    pad: trackpad::Preview,
    swipe_apps: Vec<String>,
    /// The page shown.
    page: usize,
    size: (u32, u32),
    /// How far the page is scrolled down.
    scroll: f32,
    /// The page's height last drawn (to keep the scroll in range).
    content_h: f32,
    /// The same for the sidebar (a small window does not fit every page).
    side_scroll: f32,
    side_h: f32,
    query: TextField,
    finding: bool,
    search_cursor: Option<usize>,
    jump_to: Option<usize>,
    focus: Option<usize>,
    last_zoom: String,
    programs: programs::Programs,
    history: history::History,
    video_options: Option<bool>,
    reveal_side: bool,
    scrolling: Option<navigation::Scroll>,
    popup_cursor: Option<usize>,
    hover: Option<Hit>,
    /// The row whose popup is open, and how far its list is scrolled
    /// (`None` until drawn: then it shows the chosen option).
    open: Option<usize>,
    popup_scroll: Option<f32>,
    /// How far the open list can scroll (when it is taller than the window).
    popup_range: f32,
    /// «Keep these display settings?», seconds left before going back.
    confirm: Option<u32>,
    /// The row being typed into.
    editing: Option<(usize, TextField)>,
    draft: editor::Draft,
    /// The slider being dragged and its value now.
    drag: Option<(usize, u32)>,
    /// Where things were drawn — for the next click.
    hits: Vec<(Rect, Hit)>,
    /// Slider tracks: row → `(x, w)` of the track.
    tracks: HashMap<usize, (f32, f32)>,
    /// Wallpaper thumbnails by value, in pixels.
    thumbs: HashMap<String, Pixmap>,
    /// Only successful writes time out. Pending operations and errors stay visible.
    status: Option<String>,
    applied_ticks: u8,
    texts: Texts,
    /// The last frame and its page half: drawn over again, not allocated
    /// anew each frame.
    frame: Option<Canvas>,
    content: Option<Canvas>,
    /// The sidebar's clickable places (drawn apart from the page's).
    side_hits: Vec<(Rect, Hit)>,
    /// What each half was last drawn from: a frame where only the other
    /// half changed (the hover moving over the page) reuses its pixels.
    side_drawn: Option<SideKey>,
    page_drawn: Option<PageKey>,
    /// Bumped on everything the keys do not see (values, status, thumbnails).
    version: u64,
}

/// What the sidebar looks like: page, hovered page, scroll, height, version.
type SideKey = (usize, Option<usize>, u32, (u32, u32), u64);
/// What the page looks like.
#[derive(Debug, Clone, PartialEq)]
struct PageKey {
    page: usize,
    hover: Option<Hit>,
    open: Option<usize>,
    popup_scroll: Option<u32>,
    popup_cursor: Option<usize>,
    drag: Option<(usize, u32)>,
    /// The text being typed and where its cursor is.
    editing: Option<(usize, String, usize)>,
    scroll: u32,
    confirm: Option<u32>,
    size: (u32, u32),
    version: u64,
}

impl SettingsView {
    pub fn new(lang: Language, values: HashMap<String, String>, env: Env) -> SettingsView {
        let mut values = values;
        let mut pages = pages(lang, &values, &env);
        trackpad::swipe_rows(lang, &mut pages, &mut values, &[]);
        SettingsView {
            swipe_apps: Vec::new(),
            lang,
            values,
            env,
            pages,
            diagnostics: diagnostics::State::default(),
            shortcuts: shortcuts::Editor::default(),
            pad: trackpad::Preview::default(),
            page: 0,
            size: SIZE,
            scroll: 0.0,
            content_h: 0.0,
            side_scroll: 0.0,
            side_h: 0.0,
            query: TextField::default(),
            finding: false,
            search_cursor: None,
            jump_to: None,
            focus: None,
            last_zoom: "140".into(),
            programs: Default::default(),
            history: Default::default(),
            video_options: None,
            reveal_side: true,
            scrolling: None,
            popup_cursor: None,
            hover: None,
            open: None,
            popup_scroll: None,
            popup_range: 0.0,
            confirm: None,
            editing: None,
            draft: editor::Draft::default(),
            drag: None,
            hits: Vec::new(),
            tracks: HashMap::new(),
            thumbs: HashMap::new(),
            status: None,
            applied_ticks: 0,
            texts: Texts::default(),
            frame: None,
            content: None,
            side_hits: Vec::new(),
            side_drawn: None,
            page_drawn: None,
            version: 0,
        }
    }

    /// The settings as the file has them now (after a write, or another
    /// program changed them), and the language they are shown in.
    pub fn set_values(&mut self, lang: Language, mut values: HashMap<String, String>) {
        values.extend(self.env.devices.values.clone());
        values.extend(
            self.values
                .iter()
                .filter(|(k, _)| k.starts_with("local.") || k.starts_with("manage."))
                .map(|(k, v)| (k.clone(), v.clone())),
        );
        if let Some(decoder) = self.values.get("session.decoder") {
            values.insert("session.decoder".into(), decoder.clone());
        }
        if self.lang == lang && self.values == values {
            return;
        }
        if self.values.get("look.wallpaper") != values.get("look.wallpaper") {
            self.video_options = None;
        }
        self.lang = lang;
        self.values = values;
        self.rebuild();
        self.sync_field();
    }

    /// Input events can already be queued behind a hardware reply. Reattach
    /// active controls by identity, never by position in the old layout.
    fn rebuild(&mut self) {
        self.version += 1;
        let id = self.page_id();
        let mut pages = pages(self.lang, &self.values, &self.env);
        self.program_rows(&mut pages);
        trackpad::swipe_rows(self.lang, &mut pages, &mut self.values, &self.swipe_apps);
        let page = pages.iter().position(|p| p.id == id).unwrap_or(0);
        let changed = self.pages.get(self.page) != pages.get(page);
        if changed {
            let old = self.rows();
            let next = Self::page_rows(pages.get(page));
            let relocate = |i: usize| {
                let row = old.get(i)?;
                next.iter()
                    .position(|r| r.key == row.key && r.control == row.control)
            };
            let drag = self.drag.and_then(|(i, v)| {
                let j = relocate(i)?;
                matches!(next[j].control, Control::Slider { min, max } if (min..=max).contains(&v))
                    .then_some((j, v))
            });
            let open = self.open.and_then(relocate);
            let editing = self.editing.as_ref().and_then(|(i, _)| relocate(*i));
            let jump = self.jump_to.and_then(relocate);
            let focus = self.focus.and_then(relocate);
            let track = self.drag.and_then(|(i, _)| self.tracks.get(&i).copied());
            self.hits.clear();
            self.hover = None;
            self.tracks.clear();
            if let (Some((j, _)), Some(track)) = (drag, track) {
                self.tracks.insert(j, track);
            }
            self.drag = drag;
            self.open = open;
            if open.is_none() {
                self.popup_cursor = None;
                self.popup_scroll = None;
            }
            self.editing = self
                .editing
                .take()
                .and_then(|(_, field)| editing.map(|i| (i, field)));
            self.jump_to = jump;
            self.focus = focus;
        }
        self.pages = pages;
        self.page = page;
    }

    pub fn set_system(
        &mut self,
        monitors: Vec<crate::model::Monitor>,
        hardware: &HashMap<String, String>,
    ) {
        self.env.monitors = monitors;
        self.values
            .retain(|key, _| !key.starts_with("keyboard.") && !key.starts_with("display."));
        self.values.extend(hardware.clone());
        self.rebuild();
    }

    pub fn searching(&self) -> bool {
        !self.query.is_empty()
    }

    /// The inventories arrive independently. Never replace values owned by
    /// the other reader (including the optimistic value of a pending edit).
    pub fn set_inventory(&mut self, mut devices: crate::model::Devices) -> bool {
        devices.values.extend(
            self.env
                .devices
                .values
                .iter()
                .filter(|(k, _)| k.starts_with("device.pad."))
                .map(|(k, v)| (k.clone(), v.clone())),
        );
        self.set_devices(devices)
    }

    pub fn set_pad(
        &mut self,
        values: HashMap<String, String>,
        capable: bool,
        replaced: bool,
    ) -> bool {
        let changed = self.env.trackpad != capable;
        self.env.trackpad = capable;
        if replaced {
            let is_pad = |i| {
                self.rows()
                    .get(i)
                    .is_some_and(|r: &&Row| r.key.starts_with("device.pad."))
            };
            let drop_drag = self.drag.is_some_and(|(i, _)| is_pad(i));
            let drop_text = self.editing.as_ref().is_some_and(|(i, _)| is_pad(*i));
            if drop_drag {
                self.drag = None;
            }
            if drop_text {
                self.editing = None;
            }
        }
        let mut devices = self.env.devices.clone();
        devices
            .values
            .retain(|key, _| !key.starts_with("device.pad."));
        devices.values.extend(values);
        if self.set_devices(devices) {
            return true;
        }
        if changed || replaced {
            self.version += 1;
            return true;
        }
        false
    }

    pub fn set_devices(&mut self, devices: crate::model::Devices) -> bool {
        if self.env.devices == devices
            && devices
                .values
                .iter()
                .all(|(k, v)| self.values.get(k) == Some(v))
        {
            return false;
        }
        self.values.retain(|key, _| !key.starts_with("device."));
        self.values.extend(devices.values.clone());
        self.env.devices = devices;
        self.rebuild();
        true
    }

    pub fn language(&self) -> Language {
        self.lang
    }

    /// The id of the page shown.
    pub fn page_id(&self) -> &'static str {
        self.pages.get(self.page).map_or("", |p| p.id)
    }

    /// «Keep these display settings?» with `seconds` left, or gone.
    pub fn set_confirm(&mut self, seconds: Option<u32>) {
        self.confirm = seconds;
        if seconds.is_some() {
            self.open = None;
            self.drag = None;
            self.editing = None;
        }
    }

    pub fn set_status(&mut self, status: Option<String>) {
        self.version += 1;
        self.applied_ticks = 0;
        self.status = status;
    }

    pub fn applied(&mut self) {
        self.set_status(Some(t(self.lang, "settings.applied").into()));
        self.applied_ticks = 3;
    }

    /// The window already wakes once a second for display confirmations.
    pub fn tick(&mut self) -> Action {
        if self.shortcuts.tick() {
            self.version += 1;
            return Action::Redraw;
        }
        if self.applied_ticks == 0 {
            return Action::Nothing;
        }
        self.applied_ticks -= 1;
        if self.applied_ticks == 0 {
            self.set_status(None);
            return Action::Redraw;
        }
        Action::Nothing
    }

    /// Open on the page with this id (`mimshel settings dock`).
    pub fn show_page(&mut self, id: &str) {
        if let Some(i) = self.pages.iter().position(|p| p.id == id) {
            self.select(i);
        }
    }

    /// The wallpapers the page shows, to make thumbnails for.
    pub fn wallpapers(&self) -> Vec<String> {
        self.pages
            .iter()
            .find_map(|p| match &p.kind {
                PageKind::Wallpaper(list, _) => Some(list.iter().map(|w| w.0.clone()).collect()),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// A thumbnail `thumb_size` pixels for wallpaper `value`.
    pub fn set_thumb(&mut self, value: String, pixmap: Pixmap) {
        self.version += 1;
        let visible = self.wallpapers();
        self.thumbs.retain(|name, _| visible.contains(name));
        if visible.contains(&value) {
            self.thumbs.insert(value, pixmap);
        }
    }

    pub fn has_thumb(&self, value: &str) -> bool {
        self.thumbs.contains_key(value)
    }

    /// Thumbnail size in points.
    pub fn thumb_size() -> (u32, u32) {
        THUMB
    }

    fn rows(&self) -> Vec<&Row> {
        Self::page_rows(self.pages.get(self.page))
    }

    fn page_rows(page: Option<&Page>) -> Vec<&Row> {
        match page.map(|p| &p.kind) {
            Some(PageKind::Rows(groups)) => groups.iter().flat_map(|g| &g.rows).collect(),
            Some(PageKind::Wallpaper(_, rows)) => rows.iter().collect(),
            _ => Vec::new(),
        }
    }

    fn value(&self, key: &str) -> &str {
        self.values.get(key).map_or("", String::as_str)
    }

    fn search_term(&self) -> String {
        let q = self.query.text().trim().to_lowercase();
        if !q.is_empty() && !self.pages.iter().any(|p| self.matches_page(p, &q)) {
            let other = mimshel_core::search::swap_layout(&q);
            if other != q && self.pages.iter().any(|p| self.matches_page(p, &other)) {
                return other;
            }
        }
        q
    }

    fn matches_page(&self, page: &Page, q: &str) -> bool {
        if q.is_empty() || page.title.to_lowercase().contains(q) || page.id.contains(q) {
            return true;
        }
        let aliases = match page.id {
            "devices" => {
                "devices наушники звук громкость батарея оборудование микрофон питание audio battery"
            }
            "health" => "status diagnostics doctor состояние проверка ошибки проблемы",
            "sound" => "volume microphone headphones громкость микрофон наушники звук",
            "bluetooth" => "headphones наушники блютуз bluetooth",
            "displays" => "xrandr screen display monitor частота разрешение экран монитор",
            "keyboard" => "keys клавиши раскладка",
            "trackpad" => {
                "тачпад тачпат трекпад жесты touchpad gestures swipe pinch прокрутка scroll"
            }
            "shortcuts" => "keys горячие клавиши комбинации клавиатура hotkeys",
            "power" => "battery батарея питание энергия",
            "wallpaper" => {
                "catalog pexels infinitylooper video live wallpaper resolution frame rate fps decoder gpu hardware va-api vaapi nvidia nvdec amd intel cpu декодер видеокарта процессор ускорение 720p 1080p 4k каталог видео живые обои разрешение частота кадров плавность фпс"
            }
            _ => "",
        };
        aliases.contains(q)
            || matches!(&page.kind,PageKind::Wallpaper(_,rows) if rows.iter().any(|r|Self::matches_row(r,q)))
            || (page.kind == PageKind::Health && self.diagnostics.matches(self.lang, q))
            || (page.kind == PageKind::Shortcuts && self.shortcuts.matches(self.lang, q))
            || matches!(&page.kind,PageKind::Rows(groups) if groups.iter().any(|g|
            g.title.as_ref().is_some_and(|s|s.to_lowercase().contains(q)) ||
            g.rows.iter().any(|r| Self::matches_row(r,q))))
    }

    fn matches_row(row: &Row, q: &str) -> bool {
        !q.is_empty()
            && (row.label.to_lowercase().contains(q)
                || row.key.to_lowercase().contains(q)
                || matches!(&row.control, Control::Choice(opts) if opts.iter().any(|(value,label)| label.to_lowercase().contains(q) || value.to_lowercase().contains(q)))
                || match row.key.as_str() {
                    "dock.hide" => {
                        "автоскрытие автоскрывание максимизировано auto-hide autohide".contains(q)
                    }
                    "lock.idle_minutes" => "таймер timer".contains(q),
                    "look.language" => "язык language".contains(q),
                    _ => false,
                }
                || row
                    .hint
                    .as_ref()
                    .is_some_and(|h| h.to_lowercase().contains(q)))
    }

    fn result(&self) -> Option<usize> {
        let q = self.search_term();
        self.search_cursor
            .filter(|&i| self.pages.get(i).is_some_and(|p| self.matches_page(p, &q)))
            .or_else(|| {
                self.pages
                    .iter()
                    .position(|p| p.title.to_lowercase() == q || p.id == q)
            })
            .or_else(|| {
                self.pages.iter().position(|p| {
                    matches!(
                        (p.id, q.as_str()),
                        (
                            "displays",
                            "экран" | "монитор" | "screen" | "monitor" | "xrandr"
                        ) | ("appearance", "русский" | "english" | "язык" | "language")
                            | ("dock", "автоскрытие" | "autohide" | "auto-hide")
                    )
                })
            })
            .or_else(|| self.pages.iter().position(|p| self.matches_page(p, &q)))
    }

    fn find_result(&mut self, i: usize) -> Action {
        self.finding = false;
        self.version += 1;
        if let PageKind::Link(command) = &self.pages[i].kind {
            return Action::Open(command.clone());
        }
        self.select(i);
        let q = self.search_term();
        if self.page_id() == "health" {
            self.diagnostics.find(self.lang, &q);
        }
        if !q.is_empty() {
            self.jump_to = self
                .rows()
                .iter()
                .position(|row| Self::matches_row(row, &q));
            self.focus = self.jump_to;
            if self.page_id() == "wallpaper" && self.focus.is_some() {
                self.video_options = Some(true);
            }
            if self.page_id() == "trackpad"
                && let Some(index) = self.jump_to
                && let PageKind::Rows(groups) = &self.pages[i].kind
            {
                let mut end = 0;
                if let Some(tab) = groups.iter().position(|g| {
                    end += g.rows.len();
                    index < end
                }) {
                    self.pad.select(tab);
                    self.preview_row(index, false);
                }
            }
        }
        Action::Redraw
    }

    fn reset_query(&mut self) {
        self.query.clear();
        self.shortcuts.reveal = true;
        self.search_cursor = None;
        self.reveal_side = true;
        self.finding = false;
        self.side_scroll = 0.0;
        self.version += 1;
    }

    fn select(&mut self, page: usize) {
        self.diagnostics.leave();
        self.shortcuts.reset();
        self.pad = trackpad::Preview::default();
        self.page = page;
        if self.page_id() == "trackpad" {
            self.pad.select(0);
        }
        self.jump_to = None;
        self.focus = None;
        self.hits.clear();
        self.tracks.clear();
        self.reveal_side = true;
        self.popup_cursor = None;
        self.scroll = 0.0;
        self.open = None;
        self.editing = None;
        self.drag = None;
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        // The open popup is on top of everything and drawn last.
        self.hits
            .iter()
            .rev()
            .chain(self.side_hits.iter().rev())
            .find(|(r, _)| inside(*r, x, y))
            .map(|(_, h)| *h)
    }

    /// Something changed now: remember it right away, so the window shows
    /// it before the file is read back.
    fn set(&mut self, key: String, value: String) -> Action {
        self.version += 1;
        if key.starts_with("local.") {
            self.values.insert(key, value);
            self.rebuild();
            return Action::Redraw;
        }
        if key.starts_with("manage.") {
            return Action::Set(key, value);
        }
        if key == "look.wallpaper" {
            self.video_options = None;
            self.values
                .insert("look.wallpaper_external".into(), "false".into());
            if mimshel_core::wallpaper::live(&value) {
                self.values
                    .insert("look.wallpaper_play".into(), "true".into());
            }
        } else if self.value(&key) == value {
            return Action::Redraw;
        }
        if key == "dock.zoom" && value == "false" && self.value(&key).parse::<u32>().is_ok() {
            self.last_zoom = self.value(&key).to_owned();
        }
        if key.starts_with("device.") {
            self.env.devices.values.insert(key.clone(), value.clone());
        }
        self.values.insert(key.clone(), value.clone());
        self.rebuild();
        Action::Set(key, value)
    }

    pub fn press(&mut self, x: f32, y: f32) -> Action {
        let hit = self.hit(x, y);
        self.draft.paste = None;
        if !self.history.preview.is_empty() {
            return match hit {
                Some(Hit::ResetYes) => self.confirm_defaults(true),
                Some(Hit::ResetNo) => self.confirm_defaults(false),
                _ => Action::Nothing,
            };
        }
        if self.draft.closing {
            return match hit {
                Some(hit @ (Hit::SaveEdit | Hit::DiscardEdit | Hit::CancelEdit)) => {
                    self.close_choice(hit)
                }
                _ => Action::Nothing,
            };
        }
        // While «Keep these display settings?» is up, only its buttons work.
        if self.confirm.is_some() {
            return match hit {
                Some(Hit::Keep) => Action::Keep,
                Some(Hit::Revert) => Action::Revert,
                _ => Action::Nothing,
            };
        }
        if let Some(row) = self.open.take() {
            self.popup_cursor = None;
            if let Some(Hit::Option(i)) = hit {
                return self.choose(row, i);
            }
            // A click beside the popup only closes it.
            return Action::Redraw;
        }
        if self.editing.is_some() && hit != self.editing.as_ref().map(|e| Hit::Control(e.0)) {
            if let Some(Hit::Page(i)) = hit {
                return self.commit_to(After::Page(i));
            }
            let done = self.commit_to(After::Stay);
            if matches!(done, Action::Set(..)) || self.editing.is_some() {
                return done;
            }
        }
        if self.focus.take().is_some() {
            self.version += 1;
        }
        if self.finding {
            self.version += 1;
            self.finding = false;
        }
        if self.grab_scroll(x, y) {
            return Action::Redraw;
        }
        match hit {
            Some(Hit::Favorite(page, row)) => self.favorite(page, row),
            Some(Hit::Undo) => self.undo(),
            Some(Hit::Defaults) => self.defaults(),
            Some(Hit::ResetYes | Hit::ResetNo) => Action::Nothing,
            Some(Hit::PadTab(tab)) => self.pad_tab(tab),
            Some(Hit::PadFingers(n)) => self.pad_fingers(n),
            Some(Hit::ResetPadTest) => self.reset_pad_test(),
            Some(Hit::PadTest) => Action::Nothing,
            Some(Hit::Replay) => self.replay_pad(),
            Some(Hit::Preview(i)) => {
                self.preview_row(i, true);
                Action::Redraw
            }
            Some(Hit::Health(target)) => self.health_click(target),
            Some(Hit::Shortcut(target)) => self.shortcut_click(target),
            Some(Hit::Inline(row, option)) => self.choose(row, option),
            Some(Hit::Find) => {
                self.shortcuts.reset();
                self.finding = true;
                self.version += 1;
                Action::Redraw
            }
            Some(Hit::Clear) => {
                self.reset_query();
                Action::Redraw
            }
            Some(Hit::Page(i)) => {
                self.stop_recording(false);
                self.find_result(i)
            }
            Some(Hit::Control(i)) => self.activate(i, x),
            Some(Hit::Number(i)) => self.number(i),
            Some(Hit::Wallpaper(i)) => {
                let value = self.wallpapers().get(i).cloned();
                value.map_or(Action::Nothing, |v| self.set("look.wallpaper".into(), v))
            }
            Some(Hit::VideoOptions) => {
                self.video_options = Some(!self.show_video_options());
                self.focus = None;
                self.hits.clear();
                self.version += 1;
                Action::Redraw
            }
            Some(Hit::DesktopSettings) => self.open_setting("parts", "parts.desktop"),
            Some(Hit::Pick) => Action::PickWallpaper,
            Some(Hit::PickVideo) => Action::PickVideo,
            Some(Hit::Catalog) => Action::Catalog,
            Some(Hit::WallOption(key)) => {
                self.set(key.into(), (self.value(key) != "true").to_string())
            }
            Some(Hit::Open) => match &self.pages[self.page].kind {
                PageKind::Link(command) => Action::Open(command.clone()),
                _ => Action::Nothing,
            },
            Some(Hit::Keep) => Action::Keep,
            Some(Hit::Revert) => Action::Revert,
            Some(Hit::SaveEdit | Hit::DiscardEdit | Hit::CancelEdit | Hit::Option(_)) | None => {
                Action::Nothing
            }
        }
    }

    fn activate(&mut self, i: usize, x: f32) -> Action {
        self.preview_row(i, false);
        let Some(row) = self.rows().get(i).map(|r| (*r).clone()) else {
            return Action::Nothing;
        };
        match row.control {
            Control::Choice(_) => {
                self.open = Some(i);
                self.popup_cursor = None;
                self.popup_scroll = None;
                Action::Redraw
            }
            Control::Switch { on, off } => {
                let value = if self.value(&row.key) != off {
                    off
                } else if row.key == "dock.zoom" {
                    self.last_zoom.clone()
                } else {
                    on
                };
                self.set(row.key, value)
            }
            Control::Slider { min, max } => {
                let v = self.slider_at(i, x, min, max);
                self.drag = Some((i, v));
                Action::Redraw
            }
            // An action, not a value: always sent.
            Control::Button(_) if row.key == "system.external" => crate::model::LINKS
                .iter()
                .find(|l| l.0 == self.page_id())
                .map_or(Action::Nothing, |l| {
                    Action::Open(l.3.iter().map(|s| s.to_string()).collect())
                }),
            Control::Button(_) if row.key == "keyboard.shortcuts" => {
                self.reset_query();
                if let Some(i) = self.pages.iter().position(|p| p.id == "shortcuts") {
                    self.find_result(i)
                } else {
                    Action::Nothing
                }
            }
            Control::Button(_) => Action::Set(row.key, String::new()),
            Control::None => Action::Nothing,
            Control::Text => {
                if self.editing.as_ref().is_none_or(|e| e.0 != i) {
                    let text = self.value(&row.key).to_string();
                    self.start_edit(i, text);
                }
                Action::Redraw
            }
        }
    }

    fn choose(&mut self, row: usize, option: usize) -> Action {
        let choice = self.rows().get(row).and_then(|r| match &r.control {
            Control::Choice(opts) => opts.get(option).map(|o| (r.key.clone(), o.0.clone())),
            _ => None,
        });
        match choice {
            Some((key, value)) if key.ends_with("_minutes") && value == "custom" => {
                self.number(row)
            }
            Some((key, value)) => self.set(key, value),
            None => Action::Redraw,
        }
    }

    fn slider_at(&self, row: usize, x: f32, min: u32, max: u32) -> u32 {
        let Some(&(x0, w)) = self.tracks.get(&row) else {
            return min;
        };
        let k = ((x - x0) / w).clamp(0.0, 1.0);
        min + ((max - min) as f32 * k).round() as u32
    }

    pub fn motion(&mut self, x: f32, y: f32) -> Action {
        if let Some(drag) = self.scrolling {
            return self.move_scroll(drag, y);
        }
        if let Some((row, old)) = self.drag {
            let range = self.rows().get(row).and_then(|r| match r.control {
                Control::Slider { min, max } => Some((min, max)),
                _ => None,
            });
            if let Some((min, max)) = range {
                let v = self.slider_at(row, x, min, max);
                if v != old {
                    self.drag = Some((row, v));
                    return Action::Redraw;
                }
            }
            return Action::Nothing;
        }
        let hit = self.hit(x, y);
        let clear_cursor = self.open.is_some() && self.popup_cursor.take().is_some();
        if hit != self.hover || clear_cursor {
            if self.open.is_none()
                && let Some(Hit::Preview(i) | Hit::Control(i)) = hit
            {
                self.preview_row(i, false);
            }
            self.hover = hit;
            return Action::Redraw;
        }
        Action::Nothing
    }

    pub fn leave(&mut self) -> Action {
        if self.hover.take().is_some() {
            return Action::Redraw;
        }
        Action::Nothing
    }

    pub fn release(&mut self) -> Action {
        self.scrolling = None;
        let Some((row, v)) = self.drag.take() else {
            return Action::Nothing;
        };
        match self.rows().get(row).map(|r| r.key.clone()) {
            Some(key) => self.set(key, v.to_string()),
            None => Action::Redraw,
        }
    }

    /// Mouse wheel at `x`: `down` scrolls the sidebar or the page down.
    pub fn wheel(&mut self, x: f32, down: bool) -> Action {
        if self.confirm.is_some() || self.draft.closing {
            return Action::Nothing;
        }
        let step = if down { SCROLL_STEP } else { -SCROLL_STEP };
        if self.open.is_some() {
            let now = self.popup_scroll.unwrap_or(0.0);
            let to = (now + step).clamp(0.0, self.popup_range);
            if to == now {
                return Action::Nothing;
            }
            self.popup_cursor = None;
            self.popup_scroll = Some(to);
            return Action::Redraw;
        }
        let (scroll, height) = if x < SIDEBAR_W {
            (&mut self.side_scroll, self.side_h)
        } else {
            (&mut self.scroll, self.content_h)
        };
        let max = (height - self.size.1 as f32).max(0.0);
        let to = (*scroll + step).clamp(0.0, max);
        if to == *scroll {
            return Action::Nothing;
        }
        *scroll = to;
        self.open = None;
        Action::Redraw
    }

    pub fn key(&mut self, k: KeyPress) -> Action {
        self.draft.paste = None;
        if !self.history.preview.is_empty() {
            return match k.key {
                Key::Return => self.confirm_defaults(true),
                Key::Escape => self.confirm_defaults(false),
                _ => Action::Nothing,
            };
        }
        if self.draft.closing {
            return match k.key {
                Key::Return => self.close_choice(Hit::SaveEdit),
                Key::Escape => self.close_choice(Hit::CancelEdit),
                _ => Action::Nothing,
            };
        }
        if self.confirm.is_some() {
            return match k.key {
                Key::Return => Action::Keep,
                Key::Escape => Action::Revert,
                _ => Action::Nothing,
            };
        }
        if let Some(action) = self.health_key(k) {
            return action;
        }
        if let Some(action) = self.shortcut_key(k) {
            return action;
        }
        if self.editing.is_none()
            && self.open.is_none()
            && !self.finding
            && k.ctrl
            && let Key::Char(c) = k.key
        {
            match mimshel_core::input::latin(c) {
                'd' if self.focus.is_some() => return self.pin(self.focus.unwrap()),
                'z' => return self.undo(),
                _ => {}
            }
        }
        if k.key == Key::Tab {
            return self.tab(k.shift);
        }
        if let Some(action) = self.focused_key(k) {
            return action;
        }
        if let Some(action) = self.clipboard_key(k) {
            return action;
        }
        if let Some((_, field)) = &mut self.editing {
            return match k.key {
                Key::Return => self.commit_to(After::Stay),
                Key::Escape => self.cancel_edit(),
                Key::Char(c) if k.ctrl && mimshel_core::input::latin(c) == 'q' => {
                    self.request_close()
                }
                _ => match field.key_with_selection(k) {
                    Edit::Ignored => Action::Nothing,
                    edit => {
                        if edit == Edit::Changed {
                            self.draft.error = None;
                        }
                        self.version += 1;
                        Action::Redraw
                    }
                },
            };
        }
        if k.ctrl && matches!(k.key,Key::Char(c) if mimshel_core::input::latin(c)=='f') {
            self.finding = true;
            self.open = None;
            self.popup_cursor = None;
            self.version += 1;
            return Action::Redraw;
        }
        if k.key == Key::Escape && self.open.is_none() && (self.finding || !self.query.is_empty()) {
            self.reset_query();
            return Action::Redraw;
        }
        if let Some(row) = self.open {
            if k.key == Key::Escape {
                self.open = None;
                self.popup_cursor = None;
                return Action::Redraw;
            }
            if matches!(k.key, Key::Up | Key::Down | Key::Return) {
                let rows = self.rows();
                let Some(r) = rows.get(row) else {
                    return Action::Nothing;
                };
                let Control::Choice(opts) = &r.control else {
                    return Action::Nothing;
                };
                let n = opts.len();
                if n == 0 {
                    return Action::Nothing;
                }
                let at = self
                    .popup_cursor
                    .or_else(|| opts.iter().position(|o| o.0 == self.value(&r.key)))
                    .unwrap_or(0);
                if k.key == Key::Return {
                    self.open = None;
                    self.popup_cursor = None;
                    return self.choose(row, at);
                }
                self.popup_cursor = Some((at + if k.key == Key::Up { n - 1 } else { 1 }) % n);
                self.popup_scroll = None;
                self.hover = None;
                return Action::Redraw;
            }
        }
        if self.finding {
            if matches!(k.key, Key::Up | Key::Down) && !self.query.is_empty() {
                let Some(active) = self.result() else {
                    return Action::Nothing;
                };
                let n = self.pages.len();
                let step = if k.key == Key::Down { 1 } else { n - 1 };
                let q = self.search_term();
                let mut i = active;
                loop {
                    i = (i + step) % n;
                    if i == active || self.matches_page(&self.pages[i], &q) {
                        break;
                    }
                }
                self.search_cursor = Some(i);
                self.reveal_side = true;
                self.version += 1;
                return Action::Redraw;
            }
            if k.key == Key::Return {
                return match self.result() {
                    Some(i) => self.find_result(i),
                    None => Action::Nothing,
                };
            }
            if self.query.text().chars().count() >= 100 && !k.ctrl && matches!(k.key, Key::Char(_))
            {
                return Action::Nothing;
            }
            if self.query.key(k) != Edit::Ignored {
                self.side_scroll = 0.0;
                self.search_cursor = None;
                self.version += 1;
                return Action::Redraw;
            }
        }
        match k.key {
            Key::Char(c) if k.ctrl && matches!(mimshel_core::input::latin(c), 'w' | 'q') => {
                Action::Close
            }
            Key::Left | Key::Right
                if self.page_id() == "trackpad" && !self.finding && self.open.is_none() =>
            {
                self.pad_tab((self.pad.tab + if k.key == Key::Right { 1 } else { 3 }) % 4)
            }
            Key::Char(c @ ('3' | '4'))
                if self.page_id() == "trackpad"
                    && self.pad.tab == 0
                    && !k.ctrl
                    && !k.alt
                    && !self.finding
                    && self.open.is_none() =>
            {
                self.pad_fingers(if c == '3' { 3 } else { 4 })
            }
            Key::PageUp | Key::PageDown if self.open.is_none() => {
                let step = (self.size.1 as f32 - self.list_top() - 36.).max(40.);
                self.scroll = (self.scroll + if k.key == Key::PageDown { step } else { -step })
                    .clamp(0., (self.content_h - self.size.1 as f32).max(0.));
                Action::Redraw
            }
            Key::Up | Key::Down => {
                let n = self.pages.len();
                let mut i = self.page;
                let q = self.search_term();
                // Skip the pages that open another window.
                for _ in 0..n {
                    i = if k.key == Key::Up {
                        (i + n - 1) % n
                    } else {
                        (i + 1) % n
                    };
                    if self.matches_page(&self.pages[i], &q)
                        && !matches!(self.pages[i].kind, PageKind::Link(_))
                    {
                        break;
                    }
                }
                self.select(i);
                Action::Redraw
            }
            _ => Action::Nothing,
        }
    }

    /// The whole window, `(w, h)` points. A half whose look did not change
    /// since the last frame keeps its pixels (most frames only move the
    /// hover within one half).
    pub fn render(&mut self, (w, h): (u32, u32), fonts: &mut Fonts, icons: &mut Icons) -> &Canvas {
        self.size = (w.max(1), h.max(1));
        let (mut pm, fresh) = match self.frame.take() {
            Some(c) if (c.width(), c.height()) == self.size => (c, false),
            _ => {
                let mut c = Canvas::new(self.size.0, self.size.1).expect("size is not zero");
                c.fill(color(theme().bg()));
                (c, true)
            }
        };
        let hover_page = match self.hover {
            Some(Hit::Page(i)) => Some(i),
            _ => None,
        };
        let mut side: SideKey = (
            self.page,
            hover_page,
            self.side_scroll.to_bits(),
            self.size,
            self.version,
        );
        self.shortcuts.reveal |= fresh;
        if self.reveal_side || fresh || self.side_drawn.as_ref() != Some(&side) {
            self.reveal_side |= fresh;
            self.side_hits.clear();
            self.draw_sidebar(&mut pm, fonts, icons);
            side.2 = self.side_scroll.to_bits();
            self.side_drawn = Some(side);
        }
        let editing = self
            .editing
            .as_ref()
            .map(|(row, f)| (*row, f.text().to_string(), f.before_cursor().len()));
        let mut page = PageKey {
            page: self.page,
            hover: self.hover.filter(|h| !matches!(h, Hit::Page(_))),
            open: self.open,
            popup_scroll: self.popup_scroll.map(f32::to_bits),
            popup_cursor: self.popup_cursor,
            drag: self.drag,
            editing,
            scroll: self.scroll.to_bits(),
            confirm: self.confirm,
            size: self.size,
            version: self.version,
        };
        let cw = (w as f32 - SIDEBAR_W).max(1.0) as u32;
        let content = match self.content.take() {
            Some(c) if (c.width(), c.height()) == (cw, self.size.1) => Some(c),
            _ => None,
        };
        let content = match content {
            Some(c) if !fresh && self.page_drawn.as_ref() == Some(&page) => c,
            reuse => {
                let mut c = reuse
                    .unwrap_or_else(|| Canvas::new(cw, self.size.1).expect("size is not zero"));
                self.hits.clear();
                self.tracks.clear();
                c.fill(color(theme().bg()));
                let popup = self.draw_page(&mut c, fonts);
                // Content can shrink after a switch, a language change or a resize.
                let next = self
                    .scroll
                    .clamp(0., (self.content_h - self.size.1 as f32).max(0.));
                let popup = if next.to_bits() != page.scroll {
                    self.scroll = next;
                    page.scroll = next.to_bits();
                    self.hits.clear();
                    self.tracks.clear();
                    c.fill(color(theme().bg()));
                    self.draw_page(&mut c, fonts)
                } else {
                    popup
                };
                if let Some((row, x, y, bw)) = popup {
                    self.draw_popup(&mut c, fonts, row, (x, y, bw));
                }
                self.page_drawn = Some(page);
                c
            }
        };
        copy(&mut pm, &content, SIDEBAR_W);
        self.content = Some(content);
        self.frame.insert(pm)
    }

    /// Draws the page (scrolled); returns where the open popup goes:
    /// `(row, x, y, button width)` in content points.
    fn draw_page(&mut self, pm: &mut Canvas, fonts: &mut Fonts) -> Option<(usize, f32, f32, f32)> {
        let page = self.pages.get(self.page).cloned()?;
        let w = pm.width() as f32;
        let top = -self.scroll;
        let query = self.search_term();
        let mut y = top + TITLE_H;
        let mut requested_scroll = None;
        let mut popup = None;
        match &page.kind {
            PageKind::Health => {
                y = self.draw_health(pm, fonts);
            }
            PageKind::Shortcuts => {
                y = self.draw_shortcuts(pm, fonts) - self.scroll;
            }
            PageKind::Rows(groups) => {
                let mut index = 0;
                let pad = page.id == "trackpad";
                if pad {
                    y = self.draw_pad(pm, fonts, y);
                }
                for (tab, group) in groups.iter().enumerate() {
                    if pad && tab != self.pad.tab {
                        index += group.rows.len();
                        continue;
                    }
                    if let Some(title) = &group.title {
                        self.texts.draw(
                            fonts,
                            pm,
                            title,
                            &header_style(),
                            PAD + 3.0,
                            y + 3.,
                            Some(w - 2.0 * PAD),
                        );
                        y += GROUP_TITLE_H;
                    }
                    let hints: Vec<_> = group
                        .rows
                        .iter()
                        .map(|r| {
                            self.texts.wrap(
                                fonts,
                                r.hint.as_deref().unwrap_or(""),
                                &small_style(),
                                w - 2. * PAD - 28.,
                            )
                        })
                        .collect();
                    let heights: Vec<_> = group
                        .rows
                        .iter()
                        .zip(&hints)
                        .map(|(r, h)| {
                            if pad && !self.pad.visible(&r.key) {
                                0.
                            } else {
                                row_height(r) + h.len().saturating_sub(1) as f32 * HINT_H
                            }
                        })
                        .collect();
                    let box_h: f32 = heights.iter().sum();
                    if !group.rows.iter().any(|r| r.key == "look.appearance") {
                        let box_rect = (PAD, y, w - 2. * PAD, box_h);
                        fill(pm, (PAD, y + 1.5, w - 2. * PAD, box_h), [0, 0, 0, 12], 12.);
                        fill(pm, box_rect, appearance::card(), 12.);
                        outline(
                            pm,
                            box_rect,
                            alpha(theme().text(), if theme().light { 23 } else { 14 }),
                            12.,
                            1.,
                        );
                    }
                    for (n, row) in group.rows.iter().enumerate() {
                        // Hidden gestures keep their model indices for menus and search.
                        if heights[n] == 0. {
                            index += 1;
                            continue;
                        }
                        if self.jump_to == Some(index) {
                            requested_scroll = Some(
                                (y + self.scroll + heights[n] + 26. - pm.height() as f32).max(0.),
                            );
                        }
                        if n > 0 {
                            fill(
                                pm,
                                (PAD + 14.0, y, w - 2.0 * PAD - 28.0, 1.0),
                                theme().line(),
                                0.0,
                            );
                        }
                        if self.focus == Some(index) || Self::matches_row(row, &query) {
                            fill(
                                pm,
                                (PAD, y, w - 2.0 * PAD, heights[n]),
                                theme().selected(),
                                8.0,
                            );
                        }
                        // Even in compact mode the first hint must start below
                        // the 28-point dropdown or input, including its border.
                        let hint_y = y + theme().density(38., 34.);
                        for (line, hint) in hints[n].iter().enumerate() {
                            self.texts.draw(
                                fonts,
                                pm,
                                hint,
                                &small_style(),
                                PAD + 14.,
                                hint_y + line as f32 * HINT_H,
                                Some(w - 2. * PAD - 28.),
                            );
                        }
                        if pad && matches!(row.control, Control::Choice(_)) {
                            let rect = (PAD + 5., y + 3., w - 2. * PAD - 10., heights[n] - 6.);
                            if self.hover == Some(Hit::Preview(index))
                                || self.hover == Some(Hit::Control(index))
                            {
                                fill(pm, rect, theme().hover(), 8.);
                            }
                            self.hits.push((
                                (SIDEBAR_W + PAD, y, w - 2. * PAD, heights[n]),
                                Hit::Preview(index),
                            ));
                        }
                        if self.focus == Some(index) {
                            outline(
                                pm,
                                (PAD + 1., y + 1., w - 2. * PAD - 2., heights[n] - 2.),
                                theme().accent,
                                7.,
                                1.5,
                            );
                        }
                        if let Some(p) = self.draw_row(pm, fonts, row, index, y, w) {
                            popup = Some(p);
                        }
                        y += heights[n];
                        index += 1;
                    }
                    y += GROUP_GAP;
                }
                if pad && self.pad.tab == 1 {
                    for text in self.texts.wrap(
                        fonts,
                        t(self.lang, "trackpad.smooth"),
                        &small_style(),
                        w - 2. * PAD - 8.,
                    ) {
                        self.texts.draw(
                            fonts,
                            pm,
                            &text,
                            &small_style(),
                            PAD + 4.,
                            y,
                            Some(w - 2. * PAD - 8.),
                        );
                        y += HINT_H;
                    }
                }
            }
            PageKind::Wallpaper(list, playback) => {
                (y, popup) = self.draw_wallpapers(pm, fonts, list, playback, y, w);
            }
            PageKind::Link(_) => {
                let text = t(self.lang, "settings.link_text");
                self.texts
                    .draw(fonts, pm, text, &value_style(), PAD, y, Some(w - 2.0 * PAD));
                y += 32.0;
                let label = t(self.lang, "settings.open");
                let bw = self.texts.measure(fonts, label, &text_style()) + 32.0;
                let r = (PAD, y, bw, CONTROL_H + 2.0);
                self.button(pm, fonts, r, label, Hit::Open, true);
                y += 40.0;
            }
        }
        self.content_h = y + self.scroll + 6.;
        self.jump_to = None;
        if let Some(next) = requested_scroll {
            self.scroll = next;
        }
        self.scroll_bar(pm, false);
        // Keep the title and feedback visible while scrolling. Covered rows
        // must never respond to clicks on this header.
        fill(pm, (0., 0., w, TITLE_H), theme().bg(), 0.);
        if self.scroll > 0. {
            fill(pm, (0., TITLE_H - 1., w, 1.), theme().line(), 0.);
        }
        let title_width = self
            .texts
            .measure(fonts, &page.title, &title_style())
            .min(w - 2. * PAD);
        self.texts.draw(
            fonts,
            pm,
            &page.title,
            &title_style(),
            PAD,
            15.,
            Some(w - 2. * PAD),
        );
        if self.editing.is_none()
            && self.status.is_none()
            && matches!(page.id, "dock" | "terminal" | "appearance")
        {
            let label = t(self.lang, "settings.defaults");
            let bw = self.texts.measure(fonts, label, &text_style()) + 20.;
            if w - 2. * PAD - title_width > bw + 12. {
                self.button(
                    pm,
                    fonts,
                    (w - PAD - bw, 14., bw, 30.),
                    label,
                    Hit::Defaults,
                    false,
                );
            }
        }
        let message = if self.editing.is_some() {
            self.draft
                .error
                .as_deref()
                .or_else(|| Some(t(self.lang, "settings.edit_hint")))
        } else {
            self.status.as_deref().or_else(|| {
                (page.id == "appearance" && !self.hits.iter().any(|(_, h)| *h == Hit::Defaults))
                    .then(|| t(self.lang, "settings.autosave"))
            })
        };
        if let Some(msg) = message {
            let success = self.applied_ticks != 0 && self.editing.is_none();
            let info = if success {
                style(12., theme().link(), 600)
            } else {
                status_style()
            };
            let room = w - 2. * PAD - title_width - 20.;
            let mw = self.texts.measure(fonts, msg, &info);
            if success && !self.history.undo.is_empty() && page.kind != PageKind::Health {
                let label = t(self.lang, "settings.undo");
                let bw = self.texts.measure(fonts, label, &text_style()) + 20.;
                if bw <= room {
                    if mw + bw + 12. <= room {
                        self.texts
                            .draw(fonts, pm, msg, &info, w - PAD - bw - 12. - mw, 22., None);
                    }
                    self.button(
                        pm,
                        fonts,
                        (w - PAD - bw, 14., bw, 30.),
                        label,
                        Hit::Undo,
                        false,
                    );
                }
            } else if mw <= room && page.kind != PageKind::Health {
                self.texts
                    .draw(fonts, pm, msg, &info, w - PAD - mw, 22., None);
                if success && mw + 26. < room {
                    symbols::dot(pm, w - PAD - mw - 15., 29., 8., theme().accent);
                    symbols::tick(pm, w - PAD - mw - 15., 29.);
                }
            } else if self.draft.error.is_some()
                || (self.status.is_some() && self.editing.is_none())
            {
                let h = pm.height() as f32;
                let lines = self.texts.wrap(fonts, msg, &info, w - 2. * PAD);
                let height = lines.len() as f32 * HINT_H + 16.;
                fill(pm, (0., h - height, w, height), theme().toolbar(), 0.);
                for (i, text) in lines.iter().enumerate() {
                    self.texts.draw(
                        fonts,
                        pm,
                        text,
                        &info,
                        PAD,
                        h - height + 8. + i as f32 * HINT_H,
                        Some(w - 2. * PAD),
                    );
                }
                self.content_h += height;
                for (rect, _) in &mut self.hits {
                    rect.3 = rect.3.min(h - height - rect.1).max(0.);
                }
            }
        }
        for (r, hit) in &mut self.hits {
            if r.1 < TITLE_H && !matches!(hit, Hit::Defaults | Hit::Undo) {
                r.3 = (r.3 - (TITLE_H - r.1)).max(0.);
                r.1 = TITLE_H;
            }
        }
        if page.kind == PageKind::Health {
            self.health_header(pm, fonts, title_width);
        }
        if !self.history.preview.is_empty() {
            self.draw_defaults(pm, fonts);
            return None;
        }
        if self.draft.closing {
            self.draw_close(pm, fonts);
            return None;
        }
        if let Some(left) = self.confirm {
            self.draw_confirm(pm, fonts, left);
            return None;
        }
        popup
    }

    fn draw_row(
        &mut self,
        pm: &mut Canvas,
        fonts: &mut Fonts,
        row: &Row,
        index: usize,
        y: f32,
        w: f32,
    ) -> Option<(usize, f32, f32, f32)> {
        let x0 = PAD + 14.0;
        let right = w - PAD - 14.0;
        let ly = y + (theme().density(48.0, 40.0) - text_style().line_height()) / 2.0;
        let control_y = y + (theme().density(48.0, 40.0) - CONTROL_H) / 2.0;
        let cy = y + theme().density(48., 40.) / 2.;
        if row.key == "look.appearance" {
            self.samples(pm, fonts, index, y, row);
            return None;
        }
        let available = right - x0;
        let wanted = self.texts.measure(fonts, &row.label, &text_style());
        let control_w = match &row.control {
            Control::Switch { .. } => SWITCH_W,
            Control::None => 0.,
            Control::Text => FIELD_W.min(available - 129.).max(106.),
            Control::Button(label) => {
                (self.texts.measure(fonts, label, &text_style()) + 28.).min(available * 0.52)
            }
            Control::Slider { .. } => (available - wanted - 76.).clamp(104., SLIDER_W) + 66.,
            Control::Choice(_) if row.key == "look.accent" => 140.,
            Control::Choice(_) if row.key == "look.density" => {
                ((available - 154.) / 2.).clamp(83., 112.).floor() * 2.
            }
            Control::Choice(_) => {
                (available - wanted - 18.).clamp(114., (available * 0.62).max(114.))
            }
        };
        let label_w = (available - control_w - 10.).max(40.);
        self.texts
            .draw(fonts, pm, &row.label, &text_style(), x0, ly, Some(label_w));
        if row.key == "look.accent" {
            self.palette(pm, fonts, index, cy, row);
            return None;
        }
        if row.key == "look.density" {
            self.density_control(pm, fonts, index, cy, row);
            return None;
        }
        let value = self.value(&row.key).to_string();
        let hover = self.hover == Some(Hit::Control(index));
        let content_x = SIDEBAR_W;
        let mut popup = None;
        let numeric = self.editing.as_ref().is_some_and(|(i, _)| *i == index)
            && (matches!(row.control, Control::Slider { .. }) || row.key.ends_with("_minutes"));
        let control = if numeric {
            &Control::Text
        } else {
            &row.control
        };
        match control {
            Control::Choice(options) => {
                let mut label = options
                    .iter()
                    .find(|o| o.0 == value)
                    .map_or(value.as_str(), |o| o.1.as_str())
                    .to_string();
                if label.is_empty() {
                    label = t(self.lang, "settings.choose").to_string();
                }
                let bw = (self.texts.measure(fonts, &label, &text_style()) + 40.0)
                    .clamp(control_w.min(150.), control_w);
                let r = (right - bw, control_y, bw, CONTROL_H);
                fill(
                    pm,
                    r,
                    if hover || self.open == Some(index) {
                        theme().selected()
                    } else {
                        theme().bg()
                    },
                    7.,
                );
                outline(
                    pm,
                    r,
                    if self.open == Some(index) {
                        theme().accent
                    } else {
                        theme().line()
                    },
                    7.,
                    1.,
                );
                let font = if self.page_id() == "trackpad"
                    && self.texts.measure(fonts, &label, &text_style()) > bw - 34.
                {
                    style(12., theme().text(), 400)
                } else {
                    text_style()
                };
                self.texts.draw(
                    fonts,
                    pm,
                    &label,
                    &font,
                    r.0 + 10.,
                    r.1 + (CONTROL_H - font.line_height()) / 2.,
                    Some(bw - 34.),
                );
                chevrons(pm, r.0 + bw - 16.0, r.1 + CONTROL_H / 2.0);
                let hit = if self.page_id() == "trackpad" {
                    (content_x + r.0 - 6., y, bw + 12., theme().density(48., 40.))
                } else {
                    (content_x + PAD, y, w - 2. * PAD, theme().density(48., 40.))
                };
                self.hits.push((hit, Hit::Control(index)));
                if self.open == Some(index) {
                    popup = Some((index, r.0, r.1 + CONTROL_H + 4.0, bw));
                }
            }
            Control::Switch { off, .. } => {
                let on = value != *off;
                let r = (
                    right - SWITCH_W,
                    y + (theme().density(48.0, 40.0) - SWITCH_H) / 2.0,
                    SWITCH_W,
                    SWITCH_H,
                );
                fill(
                    pm,
                    r,
                    if on { theme().accent } else { theme().off() },
                    SWITCH_H / 2.0,
                );
                let kx = if on {
                    r.0 + SWITCH_W - SWITCH_H / 2.0
                } else {
                    r.0 + SWITCH_H / 2.0
                };
                if let Some(c) = circle(kx, r.1 + SWITCH_H / 2.0, SWITCH_H / 2.0 - 2.0) {
                    pm.fill_path(
                        &c,
                        &paint(KNOB),
                        tiny_skia::FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
                self.hits.push((
                    (content_x + PAD, y, w - 2. * PAD, theme().density(48., 40.)),
                    Hit::Control(index),
                ));
            }
            Control::Slider { min, max } => {
                let v = match self.drag {
                    Some((i, v)) if i == index => v,
                    _ => value.parse().unwrap_or(*min),
                };
                let track = control_w - 66.;
                let tx = right - track;
                let cy = y + theme().density(48.0, 40.0) / 2.0;
                fill(pm, (tx, cy - 2.0, track, 4.0), theme().off(), 2.0);
                let k = (v.saturating_sub(*min)) as f32 / (*max - *min).max(1) as f32;
                let kx = tx + track * k.clamp(0.0, 1.0);
                fill(pm, (tx, cy - 2.0, kx - tx, 4.0), theme().accent, 2.0);
                let radius = if hover { 10. } else { 9. };
                if theme().light {
                    symbols::dot(pm, kx, cy, radius + 1., theme().accent);
                }
                symbols::dot(pm, kx, cy, radius, KNOB);
                let text = if matches!(
                    row.key.as_str(),
                    "menubar.height" | "dock.icon_size" | "apps_panel.icon_size"
                ) {
                    format!("{v} {}", t(self.lang, "settings.pixels"))
                } else if row.key == "dock.zoom" {
                    format!("{v}%")
                } else {
                    v.to_string()
                };
                let vw = self.texts.measure(fonts, &text, &value_style());
                let number = (tx - 68., cy - 13., 57., 26.);
                outline(
                    pm,
                    number,
                    if self.hover == Some(Hit::Number(index)) {
                        theme().accent
                    } else {
                        theme().line()
                    },
                    6.,
                    1.,
                );
                self.hits.push((
                    (content_x + number.0, number.1, number.2, number.3),
                    Hit::Number(index),
                ));
                fonts.draw(
                    pm,
                    &text,
                    &value_style(),
                    number.0 + (number.2 - vw) * 0.5,
                    cy - value_style().line_height() / 2.0,
                    None,
                );
                self.tracks.insert(index, (content_x + tx, track));
                self.hits.push((
                    (
                        content_x + tx - 10.0,
                        y,
                        track + 20.0,
                        theme().density(48.0, 40.0),
                    ),
                    Hit::Control(index),
                ));
            }
            Control::Button(label) => {
                let bw = control_w;
                let r = (right - bw, control_y, bw, CONTROL_H);
                fill(
                    pm,
                    r,
                    if hover { theme().off() } else { theme().line() },
                    6.0,
                );
                let lw = self
                    .texts
                    .measure(fonts, label, &text_style())
                    .min(bw - 16.);
                self.texts.draw(
                    fonts,
                    pm,
                    label,
                    &text_style(),
                    r.0 + (bw - lw) / 2.0,
                    r.1 + 5.0,
                    Some(bw - 16.),
                );
                self.hits
                    .push(((content_x + r.0, r.1, r.2, r.3), Hit::Control(index)));
            }
            Control::None => {}
            Control::Text => {
                let fw = control_w;
                let r = (right - fw, control_y, fw, CONTROL_H);
                let editing = self.editing.as_ref().filter(|e| e.0 == index);
                fill(pm, r, theme().bg(), 6.0);
                let edge = if editing.is_some() {
                    theme().accent
                } else {
                    theme().line()
                };
                outline(pm, r, edge, 6.0, if editing.is_some() { 2.0 } else { 1.0 });
                if let Some((_, field)) = editing
                    && !field.selection().is_empty()
                {
                    let before = self
                        .texts
                        .measure(fonts, field.before_selection(), &text_style());
                    let selected = self.texts.measure(fonts, field.selection(), &text_style());
                    let width = selected.min(fw - 16. - before);
                    if width > 0. {
                        fill(
                            pm,
                            (r.0 + 8. + before, r.1 + 4., width, CONTROL_H - 8.),
                            alpha(theme().accent, 90),
                            2.,
                        );
                    }
                }
                let (text, cursor) = match editing {
                    Some((_, f)) => (
                        f.text().to_string(),
                        Some(self.texts.measure(fonts, f.before_cursor(), &text_style())),
                    ),
                    None => (value.clone(), None),
                };
                self.texts.draw(
                    fonts,
                    pm,
                    &text,
                    &text_style(),
                    r.0 + 8.0,
                    r.1 + 5.,
                    Some(fw - 16.0),
                );
                if let Some(cx) = cursor {
                    let cx = (r.0 + 8.0 + cx).min(r.0 + fw - 6.0);
                    fill(
                        pm,
                        (cx, r.1 + 5.0, 1.5, CONTROL_H - 10.0),
                        theme().text(),
                        0.0,
                    );
                }
                self.hits
                    .push(((content_x + r.0, r.1, r.2, r.3), Hit::Control(index)));
            }
        }
        popup
    }

    /// The page dimmed and a box over it: keep the display settings just
    /// tried, or go back (by itself when the time is up).
    fn draw_confirm(&mut self, pm: &mut Canvas, fonts: &mut Fonts, left: u32) {
        let (w, h) = (pm.width() as f32, pm.height() as f32);
        fill(pm, (0.0, 0.0, w, h), [0, 0, 0, 0x90], 0.0);
        let (bw, bh) = (380.0_f32.min(w - 32.0), 150.0);
        let (x, y) = ((w - bw) / 2.0, (h - bh) / 2.0);
        fill(pm, (x, y, bw, bh), theme().toolbar(), 12.0);
        outline(pm, (x, y, bw, bh), theme().line(), 12.0, 1.0);
        let title = t(self.lang, "settings.keep_title");
        let bold = Style {
            weight: 700,
            ..text_style()
        };
        self.texts
            .draw(fonts, pm, title, &bold, x + 20.0, y + 20.0, Some(bw - 40.0));
        let text = t(self.lang, "settings.keep_text").replace("{n}", &left.to_string());
        self.texts.draw(
            fonts,
            pm,
            &text,
            &value_style(),
            x + 20.0,
            y + 48.0,
            Some(bw - 40.0),
        );
        let keep = t(self.lang, "settings.keep");
        let revert = t(self.lang, "settings.revert");
        let kw = self.texts.measure(fonts, keep, &text_style()) + 32.0;
        let rw = self.texts.measure(fonts, revert, &text_style()) + 32.0;
        let by = y + bh - 20.0 - CONTROL_H - 2.0;
        let kx = x + bw - 20.0 - kw;
        self.button(
            pm,
            fonts,
            (kx, by, kw, CONTROL_H + 2.0),
            keep,
            Hit::Keep,
            true,
        );
        self.button(
            pm,
            fonts,
            (kx - 10.0 - rw, by, rw, CONTROL_H + 2.0),
            revert,
            Hit::Revert,
            false,
        );
    }

    fn draw_popup(&mut self, pm: &mut Canvas, fonts: &mut Fonts, row: usize, (x, y, bw): Rect3) {
        let rows = self.rows();
        let Some(Control::Choice(options)) = rows.get(row).map(|r| r.control.clone()) else {
            return;
        };
        let current = rows
            .get(row)
            .map(|r| self.value(&r.key).to_string())
            .unwrap_or_default();
        let widest = options
            .iter()
            .map(|o| self.texts.measure(fonts, &o.1, &text_style()))
            .fold(0.0, f32::max);
        let mw = (widest + 48.0)
            .max(bw)
            .min((pm.width() as f32 - 16.).max(1.));
        let h = pm.height() as f32;
        let w = pm.width() as f32;
        // A long list (keyboard layouts) is as tall as the window allows and
        // scrolls; it opens with the chosen option in view.
        let full = options.len() as f32 * OPTION_H + 10.0;
        let mh = full.min(h - 16.0);
        self.popup_range = full - mh;
        let scroll = match self.popup_scroll {
            Some(s) => s.clamp(0.0, self.popup_range),
            None => {
                let at = self
                    .popup_cursor
                    .or_else(|| options.iter().position(|o| o.0 == current))
                    .unwrap_or(0);
                let s = (at as f32 * OPTION_H - mh / 2.0).clamp(0.0, self.popup_range);
                self.popup_scroll = Some(s);
                s
            }
        };
        // Below the button, or above it when there is no room; never off
        // the window.
        let my = if y + mh <= h - 8.0 {
            y
        } else {
            (y - CONTROL_H - 8.0 - mh).max(8.0)
        };
        let mx = (x + bw - mw).clamp(8.0, (w - mw - 8.0).max(8.0));
        let r = (mx, my, mw, mh);
        fill(pm, r, theme().toolbar(), 8.0);
        outline(pm, r, theme().line(), 8.0, 1.0);
        for (i, (value, label)) in options.iter().enumerate() {
            let oy = my + 5.0 + i as f32 * OPTION_H - scroll;
            if oy < my + 2.0 || oy + OPTION_H > my + mh - 2.0 {
                continue;
            }
            let o = (mx + 5.0, oy, mw - 10.0, OPTION_H);
            if self.hover == Some(Hit::Option(i)) || self.popup_cursor == Some(i) {
                fill(pm, o, theme().selected(), 5.0);
            }
            if *value == current {
                check(pm, o.0 + 12.0, oy + OPTION_H / 2.0);
            }
            self.texts.draw(
                fonts,
                pm,
                label,
                &text_style(),
                o.0 + 26.0,
                oy + 4.0,
                Some(o.2 - 32.0),
            );
            self.hits
                .push(((SIDEBAR_W + o.0, o.1, o.2, o.3), Hit::Option(i)));
        }
    }

    fn button(
        &mut self,
        pm: &mut Canvas,
        fonts: &mut Fonts,
        r: Rect,
        label: &str,
        hit: Hit,
        accent: bool,
    ) {
        let hover = self.hover == Some(hit);
        let bg = match (accent, hover) {
            (true, _) => theme().accent,
            (false, true) => theme().off(),
            (false, false) => theme().line(),
        };
        fill(pm, r, bg, 6.0);
        let lw = self.texts.measure(fonts, label, &text_style());
        fonts.draw(
            pm,
            label,
            &text_style(),
            r.0 + (r.2 - lw) / 2.0,
            r.1 + (r.3 - text_style().line_height()) / 2.0,
            None,
        );
        self.hits.push(((SIDEBAR_W + r.0, r.1, r.2, r.3), hit));
    }
}

/// Lines of text already drawn, by text, style and width limit. Most
/// frames only move the hover highlight, and laying text out is most of a
/// frame's work, so each line is drawn once and then copied.
#[derive(Default)]
struct Texts {
    drawn: HashMap<(String, u32, [u8; 4], u16, u32), Canvas>,
    widths: HashMap<(String, u32, u16), f32>,
}

/// More lines than one window shows in every language: start over.
const TEXTS_MAX: usize = 1024;

impl Texts {
    fn wrap(&mut self, fonts: &mut Fonts, text: &str, style: &Style, width: f32) -> Vec<String> {
        let mut lines = Vec::new();
        let mut rest = text.trim();
        // Keep feedback bounded. The last line uses the usual ellipsis.
        while !rest.is_empty() {
            if lines.len() == 2 || self.measure(fonts, rest, style) <= width {
                lines.push(rest.to_owned());
                break;
            }
            // Prefer a word boundary. Unbroken paths and CJK text also wrap.
            let ends: Vec<_> = rest.char_indices().skip(1).map(|(i, _)| i).collect();
            let fit = ends.partition_point(|&i| self.measure(fonts, &rest[..i], style) <= width);
            let end = ends
                .get(fit.saturating_sub(1))
                .copied()
                .unwrap_or(rest.len());
            let cut = rest[..end].rfind(char::is_whitespace).unwrap_or(end);
            lines.push(rest[..cut].to_owned());
            rest = rest[cut..].trim_start();
        }
        lines
    }

    fn measure(&mut self, fonts: &mut Fonts, text: &str, style: &Style) -> f32 {
        let key = (text.to_string(), style.size.to_bits(), style.weight);
        if let Some(w) = self.widths.get(&key) {
            return *w;
        }
        if self.widths.len() > TEXTS_MAX {
            self.widths.clear();
        }
        let w = fonts.measure(text, style);
        self.widths.insert(key, w);
        w
    }

    #[allow(clippy::too_many_arguments)]
    fn draw(
        &mut self,
        fonts: &mut Fonts,
        pm: &mut Canvas,
        text: &str,
        style: &Style,
        x: f32,
        y: f32,
        max: Option<f32>,
    ) {
        if text.is_empty() {
            return;
        }
        let key = (
            text.to_string(),
            style.size.to_bits(),
            style.color,
            style.weight,
            max.map_or(0, f32::to_bits),
        );
        if !self.drawn.contains_key(&key) {
            if self.drawn.len() > TEXTS_MAX {
                self.drawn.clear();
            }
            let w = self.measure(fonts, text, style);
            let w = max.map_or(w, |m| w.min(m));
            let Some(mut line) =
                Canvas::new(w.ceil() as u32 + 2, style.line_height().ceil() as u32 + 2)
            else {
                return;
            };
            fonts.draw(&mut line, text, style, 0.0, 0.0, max);
            self.drawn.insert(key.clone(), line);
        }
        // On whole pixels: a line copied half a pixel off would blur.
        let k = pm.scale();
        if let Some(line) = self.drawn.get(&key) {
            over(pm, line, (x * k).round() as i64, (y * k).round() as i64);
        }
    }
}

/// `src` (opaque, as tall as `dst`) into `dst` from `x` points on: whole
/// rows copied. tiny-skia's `draw_pixmap` takes ~5 ms for this (it blends
/// and samples every pixel); a copy is a few hundred microseconds.
fn copy(dst: &mut Canvas, src: &Canvas, x: f32) {
    let x0 = (x * dst.scale()).round() as usize;
    let (dw, sw) = (dst.pixmap().width() as usize, src.pixmap().width() as usize);
    let rows = dst.pixmap().height().min(src.pixmap().height()) as usize;
    let w = sw.min(dw.saturating_sub(x0));
    let from = src.pixmap().data();
    let to = dst.pixmap_mut().data_mut();
    for y in 0..rows {
        let d = (y * dw + x0) * 4;
        let s = y * sw * 4;
        to[d..d + w * 4].copy_from_slice(&from[s..s + w * 4]);
    }
}

/// `src` drawn over `dst` with its top-left corner at pixel `(x, y)`:
/// plain source-over on premultiplied pixels, for the cached text lines.
fn over(dst: &mut Canvas, src: &Canvas, x: i64, y: i64) {
    let (dw, dh) = (dst.pixmap().width() as i64, dst.pixmap().height() as i64);
    let (sw, sh) = (src.pixmap().width() as i64, src.pixmap().height() as i64);
    let from = src.pixmap().data();
    let to = dst.pixmap_mut().data_mut();
    for sy in 0..sh {
        let dy = y + sy;
        if dy < 0 || dy >= dh {
            continue;
        }
        for sx in 0..sw {
            let dx = x + sx;
            if dx < 0 || dx >= dw {
                continue;
            }
            let s = ((sy * sw + sx) * 4) as usize;
            let a = u32::from(from[s + 3]);
            if a == 0 {
                continue;
            }
            let d = ((dy * dw + dx) * 4) as usize;
            for c in 0..4 {
                let under = u32::from(to[d + c]) * (255 - a);
                to[d + c] = (u32::from(from[s + c]) + (under + 127) / 255).min(255) as u8;
            }
        }
    }
}

/// `(x, y, width)` of where a popup goes.
type Rect3 = (f32, f32, f32);

fn row_height(row: &Row) -> f32 {
    if row.key == "look.appearance" {
        return theme().density(120., 111.);
    }
    if row.hint.is_some() {
        theme().density(48.0, 40.0) + HINT_H
    } else {
        theme().density(48.0, 40.0)
    }
}

fn color(c: [u8; 4]) -> Color {
    Color::from_rgba8(c[0], c[1], c[2], c[3])
}

fn fill(pm: &mut Canvas, (x, y, w, h): Rect, c: [u8; 4], r: f32) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let r = r.max(0.0).min(w / 2.0).min(h / 2.0);
    if r == 0.0 {
        if let Some(rect) = tiny_skia::Rect::from_xywh(x, y, w, h) {
            pm.fill_rect(rect, &paint(c), Transform::identity(), None);
        }
        return;
    }
    let solid = |pm: &mut Canvas, path: Option<tiny_skia::Path>| {
        if let Some(path) = path {
            pm.fill_path(
                &path,
                &paint(c),
                tiny_skia::FillRule::Winding,
                Transform::identity(),
                None,
            );
        }
    };
    // Only the rounded ends need a path; the band between them is a plain
    // rectangle, many times cheaper (a big box as one path took about a
    // millisecond). The seams fall on whole pixels.
    let k = pm.scale();
    let top = ((y + r) * k).ceil() / k;
    let bottom = ((y + h - r) * k).floor() / k;
    if r > 0.0 && bottom - top >= 4.0 {
        solid(pm, cap(x, y, w, top, r));
        solid(pm, cap(x, y + h, w, bottom, r));
        if let Some(rect) = tiny_skia::Rect::from_xywh(x, top, w, bottom - top) {
            pm.fill_rect(rect, &paint(c), Transform::identity(), None);
        }
    } else {
        solid(pm, rounded(x, y, w, h, r));
    }
}

/// One rounded end of a box `w` wide: from its edge `edge` (the top or the
/// bottom of the box) to the straight part at `inner`, corners of radius `r`.
fn cap(x: f32, edge: f32, w: f32, inner: f32, r: f32) -> Option<tiny_skia::Path> {
    let s = if inner > edge { 1.0 } else { -1.0 };
    let k = r * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(x, inner);
    pb.line_to(x, edge + s * r);
    pb.cubic_to(x, edge + s * (r - k), x + r - k, edge, x + r, edge);
    pb.line_to(x + w - r, edge);
    pb.cubic_to(
        x + w - r + k,
        edge,
        x + w,
        edge + s * (r - k),
        x + w,
        edge + s * r,
    );
    pb.line_to(x + w, inner);
    pb.close();
    pb.finish()
}

fn outline(pm: &mut Canvas, (x, y, w, h): Rect, c: [u8; 4], r: f32, width: f32) {
    let half = width / 2.0;
    if let Some(path) = rounded(x + half, y + half, w - width, h - width, r) {
        let stroke = Stroke {
            width,
            ..Stroke::default()
        };
        pm.stroke_path(&path, &paint(c), &stroke, Transform::identity(), None);
    }
}

/// The up-and-down chevrons of a popup button, centred at `(x, y)`.
fn chevrons(pm: &mut Canvas, x: f32, y: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(x - 3.5, y - 2.0);
    pb.line_to(x, y - 5.5);
    pb.line_to(x + 3.5, y - 2.0);
    pb.move_to(x - 3.5, y + 2.0);
    pb.line_to(x, y + 5.5);
    pb.line_to(x + 3.5, y + 2.0);
    line(pm, pb, theme().muted(), 1.5);
}

/// The check mark of the chosen option, centred at `(x, y)`.
fn check(pm: &mut Canvas, x: f32, y: f32) {
    let mut pb = PathBuilder::new();
    pb.move_to(x - 4.5, y);
    pb.line_to(x - 1.5, y + 3.5);
    pb.line_to(x + 4.5, y - 3.5);
    line(pm, pb, theme().text(), 1.8);
}

fn line(pm: &mut Canvas, pb: PathBuilder, c: [u8; 4], width: f32) {
    if let Some(path) = pb.finish() {
        let stroke = Stroke {
            width,
            line_cap: tiny_skia::LineCap::Round,
            line_join: tiny_skia::LineJoin::Round,
            ..Stroke::default()
        };
        pm.stroke_path(&path, &paint(c), &stroke, Transform::identity(), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::values;
    use mimshel_core::config::Config;

    pub(super) fn view() -> SettingsView {
        SettingsView::new(Language::Ru, values(&Config::default()), Env::default())
    }

    #[test]
    fn independent_system_loading_and_retry() {
        let mut v = SettingsView::new(
            Language::Ru,
            HashMap::from([
                ("display.failed".into(), "true".into()),
                ("keyboard.reading".into(), "true".into()),
            ]),
            Env {
                system: true,
                links: vec!["displays"],
                ..Default::default()
            },
        );
        v.show_page("keyboard");
        assert_eq!(v.rows()[0].key, "system.reading");
        v.show_page("displays");
        assert_eq!(v.rows()[0].key, "system.retry");
        assert!(
            matches!(&v.rows()[1].control, Control::Button(s) if s == t(v.lang, "settings.open"))
        );
        drawn(&mut v);
        let (x, y) = at(&v, Hit::Control(0));
        assert_eq!(
            v.press(x, y),
            Action::Set("system.retry".into(), String::new())
        );
        v.set_system(
            vec![],
            &HashMap::from([("keyboard.layouts".into(), "us".into())]),
        );
        assert_eq!(v.rows()[0].label, t(Language::Ru, "settings.no_outputs"));
        v.show_page("keyboard");
        assert_eq!(v.rows()[0].key, "keyboard.remove.0");
    }

    #[test]
    fn hardware_refresh_drops_stale_keys_and_keeps_current_page() {
        let mut v = SettingsView::new(
            Language::En,
            HashMap::from([
                ("keyboard.reading".into(), "true".into()),
                ("display.old.mode".into(), "800x600".into()),
            ]),
            Env {
                system: true,
                ..Default::default()
            },
        );
        v.show_page("keyboard");
        assert_eq!(v.rows()[0].key, "system.reading");
        v.set_system(
            vec![],
            &HashMap::from([("keyboard.layouts".into(), "us,ru".into())]),
        );
        assert_eq!(v.page_id(), "keyboard");
        assert!(!v.values.contains_key("display.old.mode"));
        assert!(!v.values.contains_key("keyboard.reading"));
        assert_eq!(v.rows()[0].key, "keyboard.remove.0");
    }

    #[test]
    fn trackpad_refresh_cannot_rewind_a_pending_edit_or_retarget_a_drag() {
        let mut v = view();
        v.show_page("trackpad");
        v.pad_tab(2);
        let mut pad = HashMap::from([("device.pad.speed".into(), "41".into())]);
        assert!(v.set_pad(pad.clone(), true, true));
        let mut inventory = crate::model::Devices::default();
        inventory
            .values
            .insert("device.profile".into(), "balanced".into());
        v.set("device.pad.speed".into(), "64".into());
        v.set_inventory(inventory);
        assert_eq!(v.value("device.pad.speed"), "64");
        v.set_values(Language::Ru, values(&Config::default()));
        assert_eq!(v.value("device.pad.speed"), "64");
        assert!(v.set_pad(pad.clone(), true, false));
        assert_eq!(v.value("device.pad.speed"), "41");
        assert_eq!(v.value("device.profile"), "balanced");
        drawn(&mut v);
        let i = v
            .rows()
            .iter()
            .position(|row| row.key == "device.pad.speed")
            .unwrap();
        let (x, y) = at(&v, Hit::Control(i));
        v.press(x, y);
        assert!(v.drag.is_some());
        // A new physical device can have the same capabilities and name.
        assert!(v.set_pad(pad.clone(), true, true));
        assert_eq!(v.release(), Action::Nothing);
        pad.clear();
        assert!(v.set_pad(pad, false, true));
        assert!(v.rows().iter().all(|r| r.key != "device.pad.speed"));
        assert_eq!(v.value("device.profile"), "balanced");
    }

    #[test]
    fn trackpad_discovery_keeps_the_slider_identity_until_release() {
        let mut v = view();
        v.show_page("trackpad");
        v.pad_tab(2);
        drawn(&mut v);
        let i = v
            .rows()
            .iter()
            .position(|r| r.key == "trackpad.sensitivity")
            .unwrap();
        let (x, w) = v.tracks[&i];
        let (_, y) = at(&v, Hit::Control(i));
        v.press(x + w * 0.41, y);
        let devices = crate::model::Devices {
            values: HashMap::from([
                ("device.pad.scroll".into(), "30".into()),
                ("device.pad.speed".into(), "55".into()),
            ]),
            ..Default::default()
        };
        assert!(v.set_devices(devices.clone()));
        assert_ne!(v.drag.unwrap().0, i);
        v.motion(x + w * 0.43, y);
        assert_eq!(
            v.release(),
            Action::Set("trackpad.sensitivity".into(), "43".into())
        );
        assert_eq!(v.value("device.pad.scroll"), "30");
        let version = v.version;
        assert!(!v.set_devices(devices));
        assert_eq!(version, v.version);
        drawn(&mut v);
        let i = v
            .rows()
            .iter()
            .position(|r| r.key == "device.pad.speed")
            .unwrap();
        let (x, y) = at(&v, Hit::Control(i));
        v.press(x, y);
        assert!(v.drag.is_some());
        v.set_devices(Default::default());
        assert_eq!(v.release(), Action::Nothing);
    }

    #[test]
    fn config_refresh_preserves_a_popup_and_an_active_draft() {
        let mut v = view();
        v.show_page("dock");
        v.open = Some(3);
        v.popup_cursor = Some(1);
        let mut updated = v.values.clone();
        updated.insert("terminal.osc52".into(), "off".into());
        v.set_values(Language::Ru, updated.clone());
        assert_eq!((v.open, v.popup_cursor), (Some(3), Some(1)));
        assert_eq!(v.value("terminal.osc52"), "off");
        v.show_page("terminal");
        v.editing = Some((0, TextField::with_text("draft", 5)));
        updated.insert("dock.hide".into(), "auto".into());
        v.set_values(Language::Ru, updated);
        assert_eq!(v.editing.as_ref().unwrap().1.text(), "draft");
        assert_eq!(v.value("dock.hide"), "auto");
    }

    #[test]
    fn devices_available_during_discovery() {
        let mut v = view();
        v.show_page("devices");
        assert_eq!(v.page_id(), "devices");
        v.set_devices(crate::model::Devices {
            hardware: vec![("memory", "16 GiB".to_owned())],
            ..Default::default()
        });
        assert_eq!(v.page_id(), "devices");
        v.show_page("appearance");
        v.open = Some(3);
        v.set_devices(Default::default());
        assert_eq!(v.open, Some(3));
    }

    #[test]
    fn find_setting_in_russian_and_use_escape() {
        let mut v = view();
        v.key(KeyPress {
            ctrl: true,
            ..KeyPress::plain(Key::Char('а'))
        });
        for c in "увеличение".chars() {
            v.key(KeyPress::plain(Key::Char(c)));
        }
        assert!(v.finding);
        v.key(KeyPress::plain(Key::Return));
        assert_eq!(v.page_id(), "dock");
        assert!(!v.finding);
        v.key(KeyPress::plain(Key::Escape));
        assert!(v.query.is_empty());
    }
    #[test]
    fn inline_choices_write_the_same_keys_at_minimum_size() {
        let mut v = view();
        let mut fonts = Fonts::new("Inter");
        let mut icons = Icons::new("hicolor");
        for (row, opt, key, value) in [
            (0, 1, "look.appearance", "light"),
            (1, 2, "look.accent", "violet"),
            (2, 1, "look.density", "compact"),
        ] {
            v.render(MIN_SIZE, &mut fonts, &mut icons);
            let (x, y) = at(&v, Hit::Inline(row, opt));
            assert_eq!(v.press(x, y), Action::Set(key.into(), value.into()));
            assert_eq!(v.value(key), value);
            assert_eq!(v.open, None);
            assert_eq!(v.press(x, y), Action::Redraw);
        }
    }

    #[test]
    fn search_options_layout_and_keyboard_focus() {
        let mut v = SettingsView::new(
            Language::Ru,
            values(&Config::default()),
            Env {
                system: true,
                ..Default::default()
            },
        );
        for (text, id) in [
            ("Русский", "appearance"),
            ("автоскрытие", "dock"),
            ("экран", "displays"),
            ("'rhfy", "displays"),
            ("OSC 52", "terminal"),
        ] {
            v.query = TextField::with_text(text, 0);
            v.finding = true;
            v.key(KeyPress::plain(Key::Return));
            assert_eq!(v.page_id(), id, "{text}");
            if text == "Русский" {
                assert_eq!(v.rows()[v.focus.unwrap()].key, "look.language");
            }
        }
        assert_eq!(
            v.key(KeyPress::plain(Key::Char(' '))),
            Action::Set("terminal.osc52".into(), "off".into())
        );
        v.key(KeyPress {
            shift: true,
            ..KeyPress::plain(Key::Tab)
        });
        assert_eq!(v.focus, Some(0));
        v.key(KeyPress::plain(Key::Tab));
        assert_eq!(v.focus, Some(1));
    }

    #[test]
    fn zoom_and_numeric_entry_preserve_the_allowed_range() {
        let mut v = view();
        v.show_page("dock");
        v.set("dock.zoom".into(), "215".into());
        v.activate(1, 0.);
        assert_eq!(v.value("dock.zoom"), "false");
        let mut values = v.values.clone();
        values.insert("dock.icon_size".into(), "120".into());
        v.set_values(Language::Ru, values);
        v.activate(1, 0.);
        assert_eq!(v.value("dock.zoom"), "215");
        drawn(&mut v);
        let (x, y) = at(&v, Hit::Number(0));
        v.press(x, y);
        for c in "999".chars() {
            v.key(KeyPress::plain(Key::Char(c)));
        }
        assert_eq!(v.key(KeyPress::plain(Key::Return)), Action::Redraw);
        assert!(v.draft.error.is_some());
        assert_eq!(v.value("dock.icon_size"), "120");
        v.key(KeyPress {
            ctrl: true,
            ..KeyPress::plain(Key::Char('a'))
        });
        for c in "160".chars() {
            v.key(KeyPress::plain(Key::Char(c)));
        }
        assert_eq!(
            v.key(KeyPress::plain(Key::Return)),
            Action::Set("dock.icon_size".into(), "160".into())
        );
    }

    #[test]
    fn search_finds_colors_and_can_open_the_second_result() {
        let mut v = view();
        v.show_page("dock");
        let search = |v: &mut SettingsView, text: &str| {
            v.key(KeyPress {
                ctrl: true,
                ..KeyPress::plain(Key::Char('f'))
            });
            for c in text.chars() {
                v.key(KeyPress::plain(Key::Char(c)));
            }
        };
        search(&mut v, "бирюз");
        v.key(KeyPress::plain(Key::Return));
        assert_eq!(v.page_id(), "appearance");
        assert_eq!(v.jump_to, Some(1));
        v.key(KeyPress::plain(Key::Escape));
        search(&mut v, "значк");
        let first = v.result().unwrap();
        v.key(KeyPress::plain(Key::Down));
        let next = v.result().unwrap();
        assert_ne!(first, next);
        v.key(KeyPress::plain(Key::Return));
        assert_eq!(v.page, next);
    }

    #[test]
    fn keyboard_accepts_or_cancels_a_popup_choice() {
        let mut v = view();
        v.show_page("dock");
        drawn(&mut v);
        let (x, y) = at(&v, Hit::Control(3));
        v.press(x, y);
        v.key(KeyPress::plain(Key::Up));
        v.key(KeyPress::plain(Key::Escape));
        assert_eq!(v.value("dock.hide"), "smart");
        v.press(x, y);
        v.key(KeyPress::plain(Key::Down));
        assert_eq!(
            v.key(KeyPress::plain(Key::Return)),
            Action::Set("dock.hide".into(), "auto".into())
        );
        assert!(v.open.is_none());
    }

    #[test]
    fn scrolled_content_cannot_steal_header_clicks() {
        let mut v = view();
        let mut fonts = Fonts::new("Inter");
        let mut icons = Icons::new("hicolor");
        v.render(MIN_SIZE, &mut fonts, &mut icons);
        assert_eq!(
            v.press(MIN_SIZE.0 as f32 - 4., TITLE_H + 8.),
            Action::Redraw
        );
        assert_eq!(v.motion(676., 160.), Action::Redraw);
        v.release();
        assert!(v.scroll > 0.);
        v.render(MIN_SIZE, &mut fonts, &mut icons);
        assert_eq!(v.hit(602., TITLE_H - 2.), None);
        v.key(KeyPress::plain(Key::PageDown));
        v.render((820, 1200), &mut fonts, &mut icons);
        assert_eq!(v.scroll, 0.);
        assert_eq!(v.hit(602., 103.), Some(Hit::Inline(0, 1)));
    }

    #[test]
    fn success_expires_but_errors_stay_visible() {
        let mut v = view();
        v.applied();
        assert_eq!(v.tick(), Action::Nothing);
        assert_eq!(v.tick(), Action::Nothing);
        assert_eq!(v.tick(), Action::Redraw);
        assert!(v.status.is_none());
        v.applied();
        v.set_status(Some("error".into()));
        for _ in 0..4 {
            assert_eq!(v.tick(), Action::Nothing);
        }
        assert_eq!(v.status.as_deref(), Some("error"));
    }

    #[test]
    fn switching_appearance_repaints_cached_surfaces() {
        let mut v = view();
        let mut fonts = Fonts::new("Inter");
        let mut icons = Icons::new("hicolor");
        for name in ["light", "dark"] {
            let config = Config {
                appearance: name.into(),
                ..Config::default()
            };
            mimshel_core::theme::apply(&config);
            v.set_values(Language::Ru, values(&config));
            let pm = v.render(SIZE, &mut fonts, &mut icons);
            for (x, color) in [(2, theme().panel()), (236, theme().bg())] {
                let p = pm.pixel(x, 2).unwrap();
                assert_eq!([p.red(), p.green(), p.blue(), p.alpha()], color);
            }
        }
    }

    pub(super) fn drawn(v: &mut SettingsView) {
        let mut fonts = Fonts::new("Inter");
        let mut icons = Icons::new("hicolor");
        let pm = v.render(SIZE, &mut fonts, &mut icons);
        assert_eq!((pm.width(), pm.height()), SIZE);
    }

    /// The centre of the first place that gives `hit`.
    pub(super) fn at(v: &SettingsView, hit: Hit) -> (f32, f32) {
        let (r, _) = v
            .hits
            .iter()
            .chain(&v.side_hits)
            .find(|(_, h)| *h == hit)
            .expect("drawn");
        (r.0 + r.2 / 2.0, r.1 + r.3 / 2.0)
    }

    #[test]
    fn trackpad_app_swipes_preserve_scope_after_refresh() {
        let mut v = view();
        v.show_page("trackpad");
        v.set_swipe_apps(vec!["org.example".into(), "org.example".into()]);
        let index =
            |v: &SettingsView, key: &str| v.rows().iter().position(|row| row.key == key).unwrap();
        assert_eq!(v.choose(index(&v, "local.swipe_app"), 1), Action::Redraw);
        let key = "manage.swipe.four_down.org.example";
        let i = index(&v, key);
        assert_eq!(v.value(key), "inherit");
        v.pad_fingers(4);
        drawn(&mut v);
        at(&v, Hit::Control(i));
        assert_eq!(v.choose(i, 6), Action::Set(key.into(), "search".into()));
        let mut config = Config::default();
        config
            .trackpad
            .rules
            .update(
                "org.example",
                mimshel_core::trackpad::Gesture::FourDown,
                "search",
            )
            .unwrap();
        v.set_values(Language::Ru, values(&config));
        v.set_swipe_apps(Vec::new());
        assert_eq!(v.value(key), "search");
        assert_eq!(
            v.choose(index(&v, key), 0),
            Action::Set(key.into(), "inherit".into())
        );
        v.choose(index(&v, "local.swipe_app"), 0);
        assert_eq!(v.value("trackpad.three_down"), "desktop");
        assert!(!v.rows().iter().any(|r| r.key == key));
    }

    #[test]
    fn trackpad_controls_only_offer_available_switches() {
        let mut v = view();
        v.show_page("trackpad");
        for key in ["device.pad.horizontal", "device.pad.drag_lock"] {
            assert!(!v.rows().iter().any(|r| r.key == key));
        }
        v.set_pad(
            [
                ("device.pad.horizontal".into(), "1".into()),
                ("device.pad.drag_lock".into(), "0".into()),
            ]
            .into(),
            true,
            true,
        );
        for key in [
            "device.pad.horizontal",
            "device.pad.drag_lock",
            "trackpad.pinch_sensitivity",
            "trackpad.sensitivity",
        ] {
            assert!(v.rows().iter().any(|r| r.key == key), "{key}");
        }
    }

    #[test]
    fn trackpad_tabs_replay_rebind_and_pointer_controls() {
        let mut v = view();
        v.show_page("trackpad");
        v.set_devices(crate::model::Devices {
            values: [
                ("device.pad.tap".into(), "1".into()),
                ("device.pad.scroll".into(), "45".into()),
            ]
            .into(),
            ..Default::default()
        });
        drawn(&mut v);
        let (x, y) = at(&v, Hit::Preview(1));
        assert_eq!(v.press(x, y), Action::Redraw);
        assert!(v.open.is_none());
        let (x, y) = at(&v, Hit::Control(1));
        assert_eq!(v.press(x, y), Action::Redraw);
        drawn(&mut v);
        let (x, y) = at(&v, Hit::Option(5));
        assert_eq!(
            v.press(x, y),
            Action::Set("trackpad.three_up".into(), "search".into())
        );
        drawn(&mut v);
        let (x, y) = at(&v, Hit::PadTab(1));
        v.press(x, y);
        drawn(&mut v);
        assert_eq!(v.pad.tab, 1);
        assert!(!v.hits.iter().any(|h| h.1 == Hit::Control(1)));
        let pinch = v
            .rows()
            .iter()
            .position(|row| row.key == "trackpad.pinch")
            .unwrap();
        assert_eq!(
            v.choose(pinch, 8),
            Action::Set("trackpad.pinch".into(), "off".into())
        );
        v.key(KeyPress::plain(Key::Right));
        drawn(&mut v);
        let i = v
            .rows()
            .iter()
            .position(|row| row.key == "device.pad.tap")
            .unwrap();
        let (x, y) = at(&v, Hit::Control(i));
        assert_eq!(
            v.press(x, y),
            Action::Set("device.pad.tap".into(), "0".into())
        );
        v.show_page("keyboard");
        v.show_page("health");
        assert!(!v.animating_preview());
    }

    #[test]
    fn trackpad_finger_switch_and_search_address_the_correct_row() {
        let mut v = view();
        v.show_page("trackpad");
        drawn(&mut v);
        let row = v
            .rows()
            .iter()
            .position(|row| row.key == "trackpad.four_left")
            .unwrap();
        assert!(!v.hits.iter().any(|h| h.1 == Hit::Control(row)));
        let (x, y) = at(&v, Hit::PadFingers(4));
        let (old_x, old_y) = at(&v, Hit::Preview(3));
        v.press(x, y);
        v.motion(old_x, old_y);
        assert_eq!(v.press(old_x, old_y), Action::Nothing);
        drawn(&mut v);
        assert!(!v.hits.iter().any(|h| h.1 == Hit::Control(1)));
        let (x, y) = at(&v, Hit::Control(row));
        v.press(x, y);
        drawn(&mut v);
        let (x, y) = at(&v, Hit::Option(2));
        assert_eq!(
            v.press(x, y),
            Action::Set("trackpad.four_left".into(), "previous".into())
        );
        assert_eq!(v.key(KeyPress::plain(Key::Char('3'))), Action::Redraw);
        drawn(&mut v);
        assert!(v.hits.iter().any(|h| h.1 == Hit::Control(1)));
        v.finding = true;
        for ch in "four_left".chars() {
            v.key(KeyPress::plain(Key::Char(ch)));
        }
        v.key(KeyPress::plain(Key::Return));
        drawn(&mut v);
        assert!(v.hits.iter().any(|h| h.1 == Hit::Control(row)));
        assert!(!v.hits.iter().any(|h| h.1 == Hit::Control(1)));
    }

    #[test]
    fn pages_switch_from_the_sidebar_and_keys() {
        let mut v = view();
        drawn(&mut v);
        let (x, y) = at(&v, Hit::Page(3));
        assert_eq!(v.press(x, y), Action::Redraw);
        assert_eq!(v.pages[v.page].id, "dock");
        v.key(KeyPress::plain(Key::Up));
        assert_eq!(v.pages[v.page].id, "menubar");
    }

    #[test]
    fn a_choice_opens_a_popup_and_sets_the_value() {
        let mut v = view();
        v.show_page("dock");
        drawn(&mut v);
        // Rows of the dock page: icon size, magnify, amount, hide.
        let (x, y) = at(&v, Hit::Control(3));
        assert_eq!(v.press(x, y), Action::Redraw);
        drawn(&mut v);
        let (x, y) = at(&v, Hit::Option(0));
        assert_eq!(
            v.press(x, y),
            Action::Set("dock.hide".into(), "never".into())
        );
        assert_eq!(v.value("dock.hide"), "never");
    }

    #[test]
    fn switch_and_slider() {
        let mut v = view();
        v.show_page("dock");
        drawn(&mut v);
        // Dragging the size slider to its right end writes the maximum.
        let (x0, w) = v.tracks[&0];
        let (_, y) = at(&v, Hit::Control(0));
        assert_eq!(v.press(x0 + 1.0, y), Action::Redraw);
        assert_eq!(v.motion(x0 + w + 50.0, y), Action::Redraw);
        assert_eq!(
            v.release(),
            Action::Set("dock.icon_size".into(), "128".into())
        );
        // Magnification off: the amount row goes away.
        drawn(&mut v);
        let (x, y) = at(&v, Hit::Control(1));
        assert_eq!(
            v.press(x, y),
            Action::Set("dock.zoom".into(), "false".into())
        );
        assert_eq!(v.rows().len(), 3);
        drawn(&mut v);
        let (x, y) = at(&v, Hit::Control(1));
        assert_eq!(v.press(x, y), Action::Set("dock.zoom".into(), "140".into()));
    }

    #[test]
    fn draft_close_choices_clipboard_and_delayed_navigation() {
        let mut v = view();
        v.show_page("terminal");
        drawn(&mut v);
        let (x, y) = at(&v, Hit::Control(0));
        v.press(x, y);
        let ctrl = |c| KeyPress {
            ctrl: true,
            ..KeyPress::plain(Key::Char(c))
        };
        v.key(ctrl('a'));
        let Action::Paste(id) = v.key(ctrl('v')) else {
            panic!()
        };
        v.pasted(id, Some("demo --title 'two words'\nignored".into()));
        assert_eq!(v.request_close(), Action::Redraw);
        drawn(&mut v);
        let (x, y) = at(&v, Hit::CancelEdit);
        v.press(x, y);
        assert!(v.editing.is_some());
        let target = v.pages.iter().position(|p| p.id == "dock").unwrap();
        drawn(&mut v);
        let (x, y) = at(&v, Hit::Page(target));
        let Action::Set(key, text) = v.press(x, y) else {
            panic!()
        };
        assert_eq!(text, "demo --title 'two words'");
        assert_eq!(v.page_id(), "terminal");
        v.field_applied(&key, &Err("disk full".into()));
        assert_eq!(v.editing.as_ref().unwrap().1.text(), text);
        assert!(v.draft.error.as_ref().unwrap().contains("disk full"));
        drawn(&mut v);
        assert!(matches!(v.press(x, y), Action::Set(..)));
        v.field_applied(&key, &Ok(()));
        assert_eq!(v.page_id(), "dock");
        v.show_page("terminal");
        v.start_edit(0, text);
        v.key(KeyPress::plain(Key::Char('z')));
        v.request_close();
        assert!(matches!(
            v.key(KeyPress::plain(Key::Return)),
            Action::Set(..)
        ));
        assert_eq!(v.field_applied(&key, &Ok(())), Some(Action::Close));
        v.start_edit(0, "z".into());
        v.key(KeyPress::plain(Key::Char('x')));
        v.request_close();
        assert_eq!(v.close_choice(Hit::DiscardEdit), Action::Close);
        assert_eq!(v.value(&key), "z");
    }

    #[test]
    fn invalid_command_keeps_its_draft_and_ignores_late_paste() {
        let mut v = view();
        v.show_page("terminal");
        v.start_edit(0, v.value("apps.terminal").into());
        v.key(KeyPress::plain(Key::Char('"')));
        assert_eq!(v.key(KeyPress::plain(Key::Return)), Action::Redraw);
        assert!(v.draft.error.is_some() && v.editing.is_some());
        let Action::Paste(id) = v.key(KeyPress {
            ctrl: true,
            ..KeyPress::plain(Key::Char('v'))
        }) else {
            panic!()
        };
        v.key(KeyPress::plain(Key::Escape));
        assert_eq!(v.pasted(id, Some("late".into())), Action::Nothing);
    }

    #[test]
    fn text_is_written_on_return_or_when_left() {
        let mut v = view();
        v.show_page("lock");
        drawn(&mut v);
        let (x, y) = at(&v, Hit::Control(2));
        assert_eq!(v.press(x, y), Action::Redraw);
        // The whole old text is selected: typing replaces it.
        for c in "Пароль".chars() {
            v.key(KeyPress::plain(Key::Char(c)));
        }
        assert_eq!(
            v.key(KeyPress::plain(Key::Return)),
            Action::Set("lock.placeholder".into(), "Пароль".into())
        );
        // Escape leaves without writing.
        drawn(&mut v);
        let (x, y) = at(&v, Hit::Control(2));
        v.press(x, y);
        v.key(KeyPress::plain(Key::Char('x')));
        assert_eq!(v.key(KeyPress::plain(Key::Escape)), Action::Redraw);
        assert_eq!(v.value("lock.placeholder"), "Пароль");
    }

    #[test]
    fn links_open_their_program() {
        let env = Env {
            links: vec!["displays"],
            ..Env::default()
        };
        let mut v = SettingsView::new(Language::En, values(&Config::default()), env);
        drawn(&mut v);
        let last = v.pages.len() - 1;
        let (x, y) = at(&v, Hit::Page(last));
        assert_eq!(
            v.press(x, y),
            Action::Open(vec!["xfce4-display-settings".into()])
        );
        assert_ne!(v.page, last, "the page stays");
        assert_eq!(
            v.key(KeyPress {
                ctrl: true,
                ..KeyPress::plain(Key::Char('w'))
            }),
            Action::Close
        );
    }

    #[test]
    fn a_small_window_scrolls_the_sidebar() {
        let env = Env {
            links: crate::model::LINKS.iter().map(|l| l.0).collect(),
            ..Env::default()
        };
        let mut v = SettingsView::new(Language::Ru, values(&Config::default()), env);
        let mut fonts = Fonts::new("Inter");
        let mut icons = Icons::new("hicolor");
        v.render(MIN_SIZE, &mut fonts, &mut icons);
        assert!(v.side_h > MIN_SIZE.1 as f32, "every page does not fit");
        assert_eq!(v.wheel(10.0, true), Action::Redraw);
        assert_eq!(v.wheel(10.0, false), Action::Redraw);
        assert_eq!(v.wheel(10.0, false), Action::Nothing, "already at the top");
    }

    #[test]
    fn a_half_that_did_not_change_keeps_its_pixels_and_clicks() {
        let mut v = view();
        v.show_page("dock");
        drawn(&mut v);
        let side_before = v.side_drawn;
        // The hover moves over the page: only the page is drawn again.
        let (x, y) = at(&v, Hit::Control(3));
        assert_eq!(v.motion(x, y), Action::Redraw);
        drawn(&mut v);
        assert_eq!(v.side_drawn, side_before);
        let (x, y) = at(&v, Hit::Page(0));
        assert_eq!(v.press(x, y), Action::Redraw);
        assert_eq!(v.pages[v.page].id, "appearance");
        // A value set from outside shows at once.
        drawn(&mut v);
        let page_before = v.page_drawn.clone();
        v.set_status(Some("Применено".into()));
        drawn(&mut v);
        assert_ne!(v.page_drawn, page_before);
    }

    fn keyboard_view() -> SettingsView {
        let layouts = (0..100)
            .map(|i| (format!("l{i}"), format!("Layout {i}")))
            .collect();
        let env = Env {
            system: true,
            layouts,
            ..Env::default()
        };
        let mut values = values(&Config::default());
        values.insert("keyboard.layouts".into(), "l0,l1".into());
        let mut v = SettingsView::new(Language::En, values, env);
        v.show_page("keyboard");
        v
    }

    #[test]
    fn layout_buttons_and_a_long_list() {
        let mut v = keyboard_view();
        drawn(&mut v);
        // «Remove» is an action: sent every time.
        let (x, y) = at(&v, Hit::Control(1));
        assert_eq!(
            v.press(x, y),
            Action::Set("keyboard.remove.1".into(), String::new())
        );
        // 98 layouts to add do not fit: the list scrolls.
        let (x, y) = at(&v, Hit::Control(2));
        assert_eq!(v.press(x, y), Action::Redraw);
        drawn(&mut v);
        assert!(v.popup_range > 0.0);
        assert_eq!(v.wheel(500.0, true), Action::Redraw);
        drawn(&mut v);
        let first_shown = v.hits.iter().find_map(|(_, h)| match h {
            Hit::Option(i) => Some(*i),
            _ => None,
        });
        assert!(first_shown.is_some_and(|i| i > 0), "{first_shown:?}");
    }

    #[test]
    fn keep_or_revert_the_displays() {
        let mut v = keyboard_view();
        v.set_confirm(Some(15));
        drawn(&mut v);
        // Only the box's buttons work meanwhile.
        let (x, y) = at(&v, Hit::Page(0));
        assert_eq!(v.press(x, y), Action::Nothing);
        let (x, y) = at(&v, Hit::Keep);
        assert_eq!(v.press(x, y), Action::Keep);
        let (x, y) = at(&v, Hit::Revert);
        assert_eq!(v.press(x, y), Action::Revert);
        assert_eq!(v.key(KeyPress::plain(Key::Escape)), Action::Revert);
        assert_eq!(v.key(KeyPress::plain(Key::Return)), Action::Keep);
        v.set_confirm(None);
        drawn(&mut v);
        assert!(!v.hits.iter().any(|(_, h)| *h == Hit::Keep));
    }

    #[test]
    fn program_filter_preserves_identity_and_omits_unavailable_gpu() {
        let mut v = view();
        v.show_page("apps");
        v.set_programs(programs::Programs {
            entries: vec![
                programs::Program {
                    id: "other.desktop".into(),
                    name: "Other".into(),
                    hidden: false,
                    gpu: None,
                },
                programs::Program {
                    id: "one.desktop".into(),
                    name: "My App".into(),
                    hidden: true,
                    gpu: Some((true, false)),
                },
            ],
            hidden_icons: vec!["clock".into()],
        });
        assert!(!v.rows().iter().any(|r| r.key.starts_with("manage.gpu.")));
        v.set("local.filter".into(), "my app".into());
        v.set("local.hidden".into(), "true".into());
        assert_eq!(v.value("local.program"), "one.desktop");
        let i = v
            .rows()
            .iter()
            .position(|r| r.key.starts_with("manage.gpu."))
            .unwrap();
        assert_eq!(
            v.activate(i, 0.),
            Action::Set("manage.gpu.1.one.desktop".into(), "true".into())
        );
        v.show_page("menubar");
        assert_eq!(v.rows().last().unwrap().key, "manage.icon.clock");
    }

    #[test]
    fn favorite_and_reset_preview_target_only_reversible_rows() {
        let mut v = view();
        v.show_page("dock");
        assert!(matches!(v.pin(0), Action::Set(_, _)));
        v.set("dock.icon_size".into(), "82".into());
        v.defaults();
        assert_eq!(v.history.preview.len(), 1);
        assert!(v.hits.is_empty());
        drawn(&mut v);
        let (x, y) = at(&v, Hit::ResetNo);
        assert_eq!(v.press(x, y), Action::Redraw);
        assert_eq!(v.value("dock.icon_size"), "82");
        v.show_page("appearance");
        drawn(&mut v);
        let (p, i, _) = v.favorite_rows().remove(0);
        let (x, y) = at(&v, Hit::Favorite(p, i));
        v.press(x, y);
        assert_eq!(v.page_id(), "dock");
        assert_eq!(v.focus, Some(0));
    }

    #[test]
    fn compact_wallpaper_link_fits_and_focuses_the_desktop_switch() {
        let mut v = view();
        v.show_page("wallpaper");
        v.set("parts.desktop".into(), "xfce".into());
        let mut fonts = Fonts::new("Inter");
        let mut icons = Icons::new("hicolor");
        v.render(MIN_SIZE, &mut fonts, &mut icons);
        let label = t(v.lang, "settings.parts");
        let width = v.texts.measure(&mut fonts, label, &text_style());
        let (r, _) = v
            .hits
            .iter()
            .find(|(_, h)| *h == Hit::DesktopSettings)
            .unwrap();
        assert!(r.2 >= width + 16. && r.0 + r.2 <= MIN_SIZE.0 as f32);
        let (x, y) = at(&v, Hit::DesktopSettings);
        v.press(x, y);
        assert_eq!(v.page_id(), "parts");
        assert_eq!(v.rows()[v.focus.unwrap()].key, "parts.desktop");
    }

    #[test]
    fn still_wallpaper_keeps_choosers_visible_and_live_reveals_options() {
        let mut v = view();
        v.show_page("wallpaper");
        v.set("look.wallpaper".into(), "/tmp/still.jpg".into());
        let mut fonts = Fonts::new("Inter");
        let mut icons = Icons::new("hicolor");
        v.render(MIN_SIZE, &mut fonts, &mut icons);
        for hit in [Hit::Pick, Hit::PickVideo, Hit::Catalog] {
            assert!(at(&v, hit).1 < MIN_SIZE.1 as f32);
        }
        assert!(!v.show_video_options());
        v.set("look.wallpaper".into(), "/tmp/test.mp4".into());
        assert!(v.show_video_options());
    }

    #[test]
    fn decoder_status_repaints_without_pointer_motion() {
        let mut v = view();
        v.show_page("wallpaper");
        v.values
            .insert("look.wallpaper".into(), "/tmp/sample.mp4".into());
        v.values.insert("look.wallpaper_play".into(), "true".into());
        v.values
            .insert("look.wallpaper_external".into(), "false".into());
        let mut fonts = Fonts::new("Inter");
        let mut icons = Icons::new("hicolor");
        let mut header = |v: &mut SettingsView| {
            let frame = v.render(SIZE, &mut fonts, &mut icons);
            frame.pixmap().data().to_vec()
        };
        let empty = header(&mut v);
        assert_eq!(v.set_decoder("nvdec".into()), Action::Redraw);
        let nvdec = header(&mut v);
        assert!(nvdec != empty);
        assert_eq!(v.set_decoder("nvdec".into()), Action::Nothing);
        assert_eq!(v.set_decoder("cpu".into()), Action::Redraw);
        assert!(header(&mut v) != nvdec);
        assert_eq!(v.set_decoder("vaapi".into()), Action::Redraw);
        let vaapi = header(&mut v);
        assert_eq!(v.set_decoder("vaapi-gl".into()), Action::Redraw);
        let direct = header(&mut v);
        assert!(direct != empty && direct != vaapi);
    }

    #[test]
    fn wallpaper_menus_set_independent_limits_and_close() {
        let mut v = view();
        v.show_page("wallpaper");
        if !v.show_video_options() {
            drawn(&mut v);
            let (x, y) = at(&v, Hit::VideoOptions);
            v.press(x, y);
        }
        for (row, key, desired) in [
            (0, "look.wallpaper_resolution", "720p"),
            (1, "look.wallpaper_fps", "24"),
            (2, "look.wallpaper_decoder", "nvdec"),
        ] {
            drawn(&mut v);
            let (x, y) = at(&v, Hit::Control(row));
            assert_eq!(v.press(x, y), Action::Redraw);
            drawn(&mut v);
            assert_eq!(
                v.set_decoder("vaapi".into()),
                if row == 0 {
                    Action::Redraw
                } else {
                    Action::Nothing
                }
            );
            assert_eq!(v.open, Some(row));
            let Control::Choice(opts) = &v.rows()[row].control else {
                panic!()
            };
            let i = opts.iter().position(|o| o.0 == desired).unwrap();
            let (x, y) = at(&v, Hit::Option(i));
            assert_eq!(v.press(x, y), Action::Set(key.into(), desired.into()));
            assert_eq!(v.open, None);
        }
        assert_eq!(v.value("look.wallpaper_resolution"), "720p");
        assert_eq!(v.value("look.wallpaper_fps"), "24");
        assert_eq!(v.value("look.wallpaper_decoder"), "nvdec");
    }

    #[test]
    fn wallpaper_pick() {
        let mut v = view();
        v.show_page("wallpaper");
        drawn(&mut v);
        let (x, y) = at(&v, Hit::Wallpaper(5));
        assert_eq!(
            v.press(x, y),
            Action::Set("look.wallpaper".into(), "aurora".into())
        );
        drawn(&mut v);
        let (x, y) = at(&v, Hit::Pick);
        assert_eq!(v.press(x, y), Action::PickWallpaper);
        let (x, y) = at(&v, Hit::PickVideo);
        assert_eq!(v.press(x, y), Action::PickVideo);
        let (x, y) = at(&v, Hit::Catalog);
        assert_eq!(v.press(x, y), Action::Catalog);
        let (x, y) = at(&v, Hit::Wallpaper(1));
        assert_eq!(
            v.press(x, y),
            Action::Set("look.wallpaper".into(), "live:lagoon".into())
        );
        drawn(&mut v);
        let (x, y) = at(&v, Hit::WallOption("look.wallpaper_play"));
        assert_eq!(
            v.press(x, y),
            Action::Set("look.wallpaper_play".into(), "false".into())
        );
    }
}
