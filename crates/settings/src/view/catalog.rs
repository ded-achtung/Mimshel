//! One catalog shared by both wallpaper pickers. No networking or file I/O in the view.
use super::*;
use mimshel_core::input::latin;
use mimshel_widgets::wallpapers::Card;

pub const PER_PAGE: usize = 6;
pub const SIZE: (u32, u32) = (916, 566);
pub const MIN: (u32, u32) = (680, 458);
const SIDE: f32 = 172.;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Category {
    All,
    Local,
    Nature,
    Mountains,
    Water,
    Rain,
    Winter,
    Sunset,
    City,
    Space,
    Fireplace,
    Abstract,
}

impl Category {
    pub const LIST: [Self; 12] = [
        Self::All,
        Self::Local,
        Self::Nature,
        Self::Mountains,
        Self::Water,
        Self::Rain,
        Self::Winter,
        Self::Sunset,
        Self::City,
        Self::Space,
        Self::Fireplace,
        Self::Abstract,
    ];

    pub fn label(self, lang: Language) -> &'static str {
        t(
            lang,
            match self {
                Self::All => "catalog.all",
                Self::Local => "catalog.local",
                Self::Nature => "catalog.nature",
                Self::Mountains => "catalog.mountains",
                Self::Water => "catalog.water",
                Self::Rain => "catalog.rain",
                Self::Winter => "catalog.winter",
                Self::Sunset => "catalog.sunset",
                Self::City => "catalog.city",
                Self::Space => "wallpaper.space",
                Self::Fireplace => "catalog.cozy",
                Self::Abstract => "catalog.abstract",
            },
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    Field,
    Search,
    Category(Category),
    Sources,
    Website(&'static str),
    Site,
    Downloads,
    GetKey,
    EnterKey,
    Forget,
    Tile(usize),
    Credit(usize),
    Prev,
    Next,
    Preview,
    Back,
    Playback,
    Video,
    Download,
    Folder,
    ConnectLoop,
    ForgetLoop,
    Cancel,
    Apply,
    Close,
    Redraw,
    Ignore,
}

pub struct CardInfo {
    pub title: String,
    pub source: String,
    pub live: bool,
    pub account: bool,
    pub saved: bool,
    pub link: bool,
    pub detail: String,
    pub image: Option<std::sync::Arc<Pixmap>>,
}

pub struct Picker {
    lang: Language,
    pub connected: bool,
    pub loop_connected: bool,
    pub preview: bool,
    pub frame: Option<Pixmap>,
    pub playing: bool,
    pub paused: bool,
    pub cancellable: bool,
    pub busy: bool,
    pub message: String,
    pub category: Category,
    pub sources: bool,
    pub tiles: Vec<CardInfo>,
    pub page: u32,
    pub next: bool,
    pub selected: Option<usize>,
    query: TextField,
    hits: Vec<(Rect, Target)>,
    hover: Option<Target>,
    focus: Target,
}

impl Picker {
    pub fn new(lang: Language, connected: bool) -> Self {
        Self {
            lang,
            connected,
            loop_connected: false,
            preview: false,
            frame: None,
            playing: false,
            paused: false,
            cancellable: false,
            busy: false,
            message: String::new(),
            category: Category::All,
            sources: false,
            tiles: Vec::new(),
            page: 1,
            next: false,
            selected: None,
            query: TextField::default(),
            hits: Vec::new(),
            hover: None,
            focus: Target::Field,
        }
    }

    pub fn query(&self) -> &str {
        self.query.text().trim()
    }

    pub fn browse(&mut self, category: Category) {
        self.category = category;
        self.query.clear();
        self.sources = false;
        self.reset();
    }

    pub fn set_preview(&mut self, active: bool) {
        self.preview = active;
        self.frame = None;
        self.playing = false;
        self.paused = false;
        self.message.clear();
        self.focus = if active {
            Target::Back
        } else {
            self.selected.map_or(Target::Field, Target::Tile)
        };
        self.hits.clear();
        self.hover = None;
    }

    pub fn reset(&mut self) {
        self.tiles.clear();
        self.message.clear();
        self.selected = None;
        self.next = false;
        self.page = 1;
        self.focus = if self.sources {
            Target::Sources
        } else {
            Target::Field
        };
        self.hover = None;
        self.retain_navigation();
    }

    // Clicks on the sidebar can arrive in the same event batch as a
    // category change. Invalidate only the controls that actually moved.
    fn retain_navigation(&mut self) {
        self.hits.retain(|(_, target)| {
            matches!(
                target,
                Target::Category(_) | Target::Sources | Target::Downloads | Target::Folder
            )
        });
    }

    fn hit(&self, x: f32, y: f32) -> Option<Target> {
        self.hits
            .iter()
            .find(|(r, _)| inside(*r, x, y))
            .map(|(_, target)| *target)
    }

    pub fn motion(&mut self, x: f32, y: f32) -> Target {
        let next = self.hit(x, y);
        if self.hover == next {
            return Target::Ignore;
        }
        self.hover = next;
        Target::Redraw
    }

    pub fn click(&mut self, x: f32, y: f32) -> Target {
        self.hit(x, y)
            .map_or(Target::Ignore, |target| self.activate(target))
    }

    fn activate(&mut self, target: Target) -> Target {
        if self.busy && !matches!(target, Target::Cancel) {
            return Target::Ignore;
        }
        self.focus = target;
        match target {
            Target::Video => Target::Playback,
            Target::Field => Target::Redraw,
            Target::Sources => {
                self.sources = !self.sources;
                self.retain_navigation();
                self.hover = None;
                self.focus = if self.sources {
                    Target::Sources
                } else {
                    Target::Field
                };
                Target::Redraw
            }
            Target::Tile(i) => {
                if self.selected == Some(i) {
                    return Target::Preview;
                }
                self.selected = Some(i);
                self.message.clear();
                Target::Redraw
            }
            _ => target,
        }
    }

    pub fn key(&mut self, k: KeyPress) -> Target {
        use Target::*;
        if k.key == Key::Escape && self.cancellable {
            return Cancel;
        }
        if k.key == Key::Escape && self.preview && !self.busy {
            return Back;
        }
        if k.key == Key::Escape && self.sources && !self.busy {
            return self.activate(Sources);
        }
        if k.key == Key::Escape || k.ctrl && matches!(k.key,Key::Char(c) if latin(c)=='q') {
            return Close;
        }
        if self.busy {
            return Ignore;
        }
        if self.preview {
            match k.key {
                Key::Char(' ')
                    if self
                        .selected
                        .and_then(|i| self.tiles.get(i))
                        .is_some_and(|t| t.live) =>
                {
                    return Playback;
                }
                Key::Tab | Key::Return => {}
                _ => return Ignore,
            }
        }
        if k.ctrl && matches!(k.key,Key::Char(c) if latin(c)=='f') {
            if self.sources {
                self.activate(Sources);
            }
            self.focus = Field;
            self.query.select_all();
            return Redraw;
        }
        match k.key {
            Key::Tab if !self.hits.is_empty() => {
                let n = self.hits.len();
                let i = self
                    .hits
                    .iter()
                    .position(|(_, target)| *target == self.focus)
                    .unwrap_or(0);
                self.focus = self.hits[(i + if k.shift { n - 1 } else { 1 }) % n].1;
                return Redraw;
            }
            Key::Return => {
                return match self.focus {
                    Field => Search,
                    Tile(i) if self.selected == Some(i) => Preview,
                    other => self.activate(other),
                };
            }
            Key::PageDown if !self.sources && self.next => return Next,
            Key::PageUp if !self.sources && self.page > 1 => return Prev,
            Key::Up | Key::Down if matches!(self.focus, Category(_)) => {
                let items = self::Category::LIST;
                let i = items
                    .iter()
                    .position(|&cat| Category(cat) == self.focus)
                    .unwrap_or(0);
                self.focus = Category(
                    items[if k.key == Key::Up {
                        i.saturating_sub(1)
                    } else {
                        (i + 1).min(items.len() - 1)
                    }],
                );
                return Redraw;
            }
            Key::Down if self.focus == Field && !self.tiles.is_empty() => {
                return self.activate(Tile(0));
            }
            _ => {}
        }
        if let Tile(i) = self.focus {
            let last = self.tiles.len().saturating_sub(1);
            return match k.key {
                Key::Char(' ') => Preview,
                Key::Left if i == 0 => Ignore,
                Key::Right | Key::Down if i == last => Ignore,
                Key::Left => self.activate(Tile(i.saturating_sub(1))),
                Key::Right => self.activate(Tile((i + 1).min(last))),
                Key::Down => self.activate(Tile((i + 3).min(last))),
                Key::Up if i < 3 => self.activate(Field),
                Key::Up => self.activate(Tile(i - 3)),
                _ => Ignore,
            };
        }
        if self.focus != Field {
            return Ignore;
        }
        if k.ctrl && matches!(k.key,Key::Char(c) if latin(c)=='a') {
            self.query.select_all();
            return Redraw;
        }
        if matches!(k.key, Key::Char(c) if !k.ctrl && (c.is_control() || self.query.text().chars().count()>=90 && self.query.selection().is_empty()))
        {
            return Ignore;
        }
        match self.query.key(k) {
            Edit::Ignored => Ignore,
            _ => Redraw,
        }
    }

    pub fn render(&mut self, size: (u32, u32), fonts: &mut Fonts) -> Canvas {
        let (w, h) = (size.0 as f32, size.1 as f32);
        let mut pm = Canvas::new(size.0, size.1).expect("positive catalog size");
        let th = theme();
        pm.fill(color(th.bg()));
        self.hits.clear();
        if self.preview {
            self.preview_panel(&mut pm, fonts, w, h);
            return pm;
        }
        self.sidebar(&mut pm, fonts, h);
        let left = SIDE + PAD;
        let width = w - left - PAD;
        let lang = self.lang;
        let title = if self.sources {
            t(lang, "catalog.sources")
        } else {
            self.category.label(lang)
        };
        fonts.draw(
            &mut pm,
            title,
            &title_style(),
            left,
            16.,
            Some(width - 275.),
        );
        self.button(
            &mut pm,
            fonts,
            (w - PAD - 264., 15., 132., 32.),
            t(lang, "catalog.folder"),
            Target::Folder,
        );
        self.button(
            &mut pm,
            fonts,
            (w - PAD - 124., 15., 124., 32.),
            t(lang, "catalog.import"),
            Target::Downloads,
        );
        if self.sources {
            self.connections(&mut pm, fonts, left, width, h);
        } else {
            self.results(&mut pm, fonts, left, width, h);
        }
        pm
    }

    fn sidebar(&mut self, pm: &mut Canvas, fonts: &mut Fonts, h: f32) {
        let th = theme();
        fill(pm, (0., 0., SIDE, h), th.panel(), 0.);
        fill(pm, (SIDE - 1., 0., 1., h), th.line(), 0.);
        symbols::badge(pm, "wallpaper", 16., 21.);
        fonts.draw(
            pm,
            t(self.lang, "wallpaper.title"),
            &style(17., th.text(), 700),
            47.,
            21.,
            Some(SIDE - 58.),
        );
        let row = ((h - 145.) / Category::LIST.len() as f32).min(37.);
        for (i, cat) in Category::LIST.into_iter().enumerate() {
            let mut y = 60. + row * i as f32;
            if i == 2 {
                fonts.draw(
                    pm,
                    t(self.lang, "catalog.topics"),
                    &header_style(),
                    20.,
                    y + 7.,
                    Some(SIDE - 36.),
                );
            }
            if i >= 2 {
                y += 30.;
            }
            let target = Target::Category(cat);
            let active = !self.sources && cat == self.category;
            let r = (10., y, SIDE - 20., row - 2.);
            if active || self.hot(target) {
                fill(pm, r, if active { th.accent } else { th.hover() }, 8.);
            }
            let s = style(
                13.5,
                if active { [255; 4] } else { th.text() },
                if active || i < 2 { 600 } else { 400 },
            );
            fonts.draw(
                pm,
                cat.label(self.lang),
                &s,
                21.,
                y + (r.3 - s.line_height()) * 0.5,
                Some(SIDE - 38.),
            );
            self.hits.push((r, target));
        }
        self.button(
            pm,
            fonts,
            (12., h - 46., SIDE - 24., 31.),
            t(
                self.lang,
                if self.sources {
                    "catalog.back"
                } else {
                    "catalog.sources"
                },
            ),
            Target::Sources,
        );
    }

    fn connections(&mut self, pm: &mut Canvas, fonts: &mut Fonts, left: f32, width: f32, h: f32) {
        use Target::*;
        let lang = self.lang;
        let th = theme();
        let label = |key| t(lang, key);
        let block = ((h - 97.) / 3.).min(146.);
        for (i, (heading, hint)) in [
            (
                "catalog.title",
                if self.loop_connected {
                    "catalog.loop_active"
                } else {
                    "catalog.sources_hint"
                },
            ),
            (
                "pexels.title",
                if self.connected {
                    "catalog.connected"
                } else {
                    "pexels.connect_hint"
                },
            ),
            ("catalog.more", "catalog.import_hint"),
        ]
        .into_iter()
        .enumerate()
        {
            let y = 61. + block * i as f32;
            fill(pm, (left, y, width, block - 9.), th.panel(), 11.);
            let x = left + 13.;
            fonts.draw(
                pm,
                if i == 0 {
                    "InfinityLooper"
                } else {
                    label(heading)
                },
                &style(15., th.text(), 600),
                x,
                y + 8.,
                Some(width - 26.),
            );
            let lines = Texts::default().wrap(fonts, label(hint), &value_style(), width - 26.);
            for (j, line) in lines.iter().take(2).enumerate() {
                fonts.draw(
                    pm,
                    line,
                    &value_style(),
                    x,
                    y + 32. + 17. * j as f32,
                    Some(width - 26.),
                );
            }
            let by = y + block - 48.;
            match i {
                0 => {
                    self.button(
                        pm,
                        fonts,
                        (x, by, 153., 29.),
                        label("catalog.web"),
                        Website("https://infinitylooper.com/free/live-wallpapers"),
                    );
                    if self.loop_connected {
                        self.button(
                            pm,
                            fonts,
                            (x + 160., by, 136., 29.),
                            label("pexels.forget"),
                            ForgetLoop,
                        );
                    } else {
                        self.button(
                            pm,
                            fonts,
                            (x + 160., by, 136., 29.),
                            label("pexels.request"),
                            Website("https://infinitylooper.com/account"),
                        );
                    }
                    self.button(
                        pm,
                        fonts,
                        (x + 303., by, 124., 29.),
                        label("pexels.connect"),
                        ConnectLoop,
                    );
                }
                1 => {
                    self.button(pm, fonts, (x, by, 153., 29.), label("pexels.web"), Site);
                    if self.connected {
                        self.button(
                            pm,
                            fonts,
                            (x + 160., by, 136., 29.),
                            label("pexels.forget"),
                            Forget,
                        );
                    } else {
                        self.button(
                            pm,
                            fonts,
                            (x + 160., by, 136., 29.),
                            label("pexels.request"),
                            GetKey,
                        );
                    }
                    self.button(
                        pm,
                        fonts,
                        (x + 303., by, 124., 29.),
                        label("pexels.connect"),
                        EnterKey,
                    );
                }
                _ => {
                    let bw = (width - 26. - 3. * 7.) / 4.;
                    for (n, (title, url)) in [
                        ("MotionBGS ↗", "https://motionbgs.com/"),
                        ("MoeWalls ↗", "https://moewalls.com/"),
                        (
                            "Mixkit ↗",
                            "https://mixkit.co/free-stock-video/live-wallpaper/",
                        ),
                        (
                            "Pixabay ↗",
                            "https://pixabay.com/videos/search/live%20wallpaper/",
                        ),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        self.button(
                            pm,
                            fonts,
                            (x + (bw + 7.) * n as f32, by, bw, 29.),
                            title,
                            Website(url),
                        );
                    }
                }
            }
        }
        fonts.draw(
            pm,
            &self.message,
            &value_style(),
            left,
            h - 29.,
            Some(width),
        );
    }

    fn results(&mut self, pm: &mut Canvas, fonts: &mut Fonts, left: f32, width: f32, h: f32) {
        use Target::*;
        let lang = self.lang;
        let label = |key| t(lang, key);
        let th = theme();
        let right = left + width;
        let sw = 94.;
        let fw = width - sw - 10.;
        let field = (left, 62., fw, 36.);
        self.hits.insert(0, (field, Field));
        fill(
            pm,
            field,
            if self.focus == Field {
                th.accent
            } else {
                th.line()
            },
            9.,
        );
        fill(pm, (left + 1.5, 63.5, fw - 3., 33.), th.panel(), 7.);
        symbols::lens(pm, left + 17., 80.);
        let tx = left + 32.;
        let fs = style(
            14.,
            if self.query.is_empty() {
                th.muted()
            } else {
                th.text()
            },
            400,
        );
        let before = self.query.before_cursor();
        let available = fw - 46.;
        let mut start = 0;
        for (i, _) in before.char_indices() {
            start = i;
            if fonts.measure(&before[i..], &fs) <= available - 2. {
                break;
            }
        }
        if !self.query.selection().is_empty() && self.focus == Field {
            fill(
                pm,
                (
                    tx,
                    69.,
                    fonts.measure(&before[start..], &fs).min(available),
                    22.,
                ),
                th.selection(),
                3.,
            );
        }
        let text = if self.query.is_empty() {
            label("catalog.placeholder")
        } else {
            &self.query.text()[start..]
        };
        let inset = if self.focus == Field && self.query.is_empty() {
            4.
        } else {
            0.
        };
        fonts.draw(pm, text, &fs, tx + inset, 71., Some(available - inset));
        if self.focus == Field {
            let cursor = fonts.measure(&before[start..], &fs).min(available);
            fill(pm, (tx + cursor, 70., 1.4, 20.), th.link(), 0.);
        }
        self.button(
            pm,
            fonts,
            (right - sw, 62., sw, 36.),
            label("panel.search"),
            Search,
        );
        let gap = 16.;
        let tw = (width - 2. * gap) / 3.;
        let step = ((h - 194.) * 0.5).min(tw * 0.64 + 54.);
        let height = step - 53.;
        for (i, tile) in self.tiles.iter().enumerate().take(PER_PAGE) {
            let x = left + (i % 3) as f32 * (tw + gap);
            let y = 117. + (i / 3) as f32 * step;
            Card {
                label: "",
                thumbnail: tile.image.as_deref(),
                live: tile.live,
                selected: self.selected == Some(i),
                hover: self.hot(Tile(i)),
            }
            .draw(pm, fonts, (x, y, tw, height));
            self.hits.push(((x, y, tw, height + 23.), Tile(i)));
            if !tile.detail.is_empty() {
                let badge = style(11., [255; 4], 600);
                let bw = (fonts.measure(&tile.detail, &badge) + 14.).min(tw - 34.);
                fill(
                    pm,
                    (x + 6., y + height - 24., bw, 19.),
                    [6, 12, 23, 186],
                    6.,
                );
                fonts.draw(
                    pm,
                    &tile.detail,
                    &badge,
                    x + 13.,
                    y + height - 21.5,
                    Some(bw - 12.),
                );
            }
            fonts.draw(
                pm,
                &tile.title,
                &style(13., th.text(), 600),
                x + 1.,
                y + height + 6.,
                Some(tw - 2.),
            );
            let ink = if !tile.link {
                th.muted()
            } else if self.hot(Credit(i)) {
                th.text()
            } else {
                th.link()
            };
            fonts.draw(
                pm,
                &tile.source,
                &style(12., ink, 400),
                x + 1.,
                y + height + 24.,
                Some(tw - 2.),
            );
            if tile.link {
                self.hits.push(((x, y + height + 23., tw, 20.), Credit(i)));
            }
        }
        let selected = self.selected.and_then(|i| self.tiles.get(i));
        let status = if !self.message.is_empty() {
            &self.message
        } else if self.tiles.is_empty() {
            label("catalog.empty")
        } else if let Some(tile) = selected {
            self.status(tile)
        } else if self.category == self::Category::Local {
            label("catalog.local_hint")
        } else {
            label("catalog.choose")
        };
        fill(pm, (left, h - 78., width, 1.), th.line(), 0.);
        fonts.draw(pm, status, &value_style(), left, h - 69., Some(width));
        let y = h - 44.;
        if self.next || self.page > 1 {
            if self.page > 1 {
                self.button(pm, fonts, (left, y, 40., 30.), "←", Prev);
            }
            let page = self.page.to_string();
            let len = fonts.measure(&page, &text_style()).min(44.);
            fonts.draw(
                pm,
                &page,
                &text_style(),
                left + 66. - len * 0.5,
                y + 6.,
                Some(44.),
            );
            if self.next {
                self.button(pm, fonts, (left + 92., y, 40., 30.), "→", Next);
            }
        }
        self.actions(pm, fonts, right, y);
    }

    fn status<'a>(&'a self, tile: &'a CardInfo) -> &'a str {
        if tile.saved {
            return &tile.title;
        }
        t(
            self.lang,
            if !tile.account {
                "catalog.retrieve"
            } else if self.loop_connected {
                "catalog.allowance"
            } else {
                "catalog.web_hint"
            },
        )
    }

    fn preview_panel(&mut self, pm: &mut Canvas, fonts: &mut Fonts, w: f32, h: f32) {
        use Target::*;
        let lang = self.lang;
        let right = w - PAD;
        let Some(i) = self.selected else { return };
        let Some(tile) = self.tiles.get(i) else {
            return;
        };
        fonts.draw(
            pm,
            &tile.title,
            &style(17., theme().text(), 600),
            PAD + 152.,
            13.,
            Some(w - 2. * PAD - 306.),
        );
        let ink = if tile.link {
            theme().link()
        } else {
            theme().muted()
        };
        fonts.draw(
            pm,
            &tile.source,
            &style(12., ink, 400),
            PAD + 152.,
            36.,
            Some(w - 2. * PAD - 306.),
        );
        if tile.link {
            self.hits
                .push(((PAD + 152., 32., w - 2. * PAD - 306., 22.), Credit(i)));
        }
        let pw = (w - 2. * PAD).min((h - 148.) * 16. / 9.);
        let ph = pw * 9. / 16.;
        let rect = ((w - pw) * 0.5, 62. + (h - 148. - ph) * 0.5, pw, ph);
        mimshel_widgets::wallpapers::preview(
            pm,
            rect,
            self.frame.as_ref().or(tile.image.as_deref()),
        );
        let status = if self.message.is_empty() {
            self.status(tile)
        } else {
            &self.message
        };
        fonts.draw(pm, status, &value_style(), PAD, h - 69., Some(w - 2. * PAD));
        let live = tile.live;
        if live && !self.busy {
            self.hits.push((rect, Video));
        }
        self.button(
            pm,
            fonts,
            (PAD, 15., 132., 32.),
            t(lang, "catalog.back"),
            Back,
        );
        self.button(
            pm,
            fonts,
            (right - 132., 15., 132., 32.),
            t(lang, "catalog.folder"),
            Folder,
        );
        if live && !self.busy {
            let key = if self.playing {
                "wallpaper.pause"
            } else if self.paused {
                "wallpaper.play"
            } else {
                "catalog.again"
            };
            self.button(pm, fonts, (PAD, h - 44., 128., 31.), t(lang, key), Playback);
        }
        self.actions(pm, fonts, right, h - 44.);
    }

    fn actions(&mut self, pm: &mut Canvas, fonts: &mut Fonts, right: f32, y: f32) {
        use Target::*;
        let lang = self.lang;
        if self.cancellable {
            self.button(
                pm,
                fonts,
                (right - 115., y, 115., 31.),
                t(lang, "action.cancel"),
                Cancel,
            );
            return;
        }
        let Some(tile) = self.selected.and_then(|i| self.tiles.get(i)) else {
            return;
        };
        let saved = tile.saved;
        let apply = (right - 99., y, 99., 31.);
        if saved {
            self.button(pm, fonts, apply, t(lang, "catalog.apply"), Apply);
        } else {
            // Reserve the Apply position to avoid applying on a double click.
            fill(pm, apply, theme().panel(), 8.);
            let s = style(13., theme().muted(), 500);
            let text = t(lang, "catalog.apply");
            let length = fonts.measure(text, &s);
            fonts.draw(
                pm,
                text,
                &s,
                apply.0 + (apply.2 - length) / 2.,
                y + (apply.3 - s.line_height()) / 2.,
                Some(apply.2 - 6.),
            );
            self.button(
                pm,
                fonts,
                (right - 192., y, 87., 31.),
                t(lang, "catalog.download"),
                Download,
            );
        }
        if !self.preview {
            let x = if saved { right - 229. } else { right - 322. };
            self.button(
                pm,
                fonts,
                (x, y, 124., 31.),
                t(lang, "catalog.preview"),
                Preview,
            );
        }
    }

    fn hot(&self, target: Target) -> bool {
        !self.busy && (self.focus == target || self.hover == Some(target))
    }

    fn button(&mut self, pm: &mut Canvas, fonts: &mut Fonts, r: Rect, text: &str, target: Target) {
        let th = theme();
        let main = matches!(target, Target::Search | Target::Apply | Target::Download);
        let hot = self.hot(target);
        let bg = match (main, hot) {
            (true, true) => mimshel_core::theme::mix(th.accent, [0, 0, 0, 255], 16),
            (true, false) => th.accent,
            (false, true) => th.selected(),
            (false, false) => th.line(),
        };
        fill(pm, r, bg, 8.);
        let s = style(13., if main { [255; 4] } else { th.text() }, 500);
        let len = fonts.measure(text, &s).min(r.2 - 10.);
        fonts.draw(
            pm,
            text,
            &s,
            r.0 + (r.2 - len) * 0.5,
            r.1 + (r.3 - s.line_height()) * 0.5,
            Some(r.2 - 8.),
        );
        self.hits.push((r, target));
    }
}

#[cfg(test)]
mod tests {
    use super::Target::*;
    use super::*;

    fn page() -> Picker {
        let mut picker = Picker::new(Language::Ru, false);
        picker.tiles = (0..PER_PAGE)
            .map(|i| CardInfo {
                title: format!("Ролик {i}"),
                source: "Wikimedia ↗".into(),
                link: i > 0,
                account: i == 1,
                saved: i == 0,
                detail: "720p · 0:32".into(),
                live: i != 0,
                image: None,
            })
            .collect();
        picker.next = true;
        picker.page = 2;
        picker
    }

    #[test]
    fn search_and_navigation_require_explicit_submission() {
        let mut picker = page();
        let k = KeyPress::plain;
        for c in "море".chars() {
            assert_eq!(picker.key(k(Key::Char(c))), Redraw);
        }
        assert_eq!(picker.query(), "море");
        assert_eq!(picker.key(k(Key::Return)), Search);
        assert_eq!(picker.key(k(Key::PageDown)), Next);
        assert_eq!(picker.key(k(Key::PageUp)), Prev);
        assert_eq!(picker.key(k(Key::Down)), Redraw);
        assert_eq!(picker.key(k(Key::Right)), Redraw);
        assert_eq!(picker.selected, Some(1));
        assert_eq!(picker.key(k(Key::Return)), Preview);
        picker.busy = true;
        assert_eq!(picker.key(k(Key::Return)), Ignore);
        assert_eq!(picker.key(k(Key::Escape)), Close);
        picker.busy = false;
        picker.browse(super::Category::Space);
        assert!(picker.query().is_empty() && picker.tiles.is_empty());
        assert_eq!(picker.page, 1);
        assert!(!picker.next && picker.selected.is_none());
    }

    #[test]
    fn preview_download_and_apply_are_separate_actions() {
        let mut fonts = Fonts::new("Inter");
        let mut picker = page();
        picker.selected = Some(2);
        for size in [MIN, SIZE] {
            for saved in [false, true] {
                picker.tiles[2].saved = saved;
                for modal in [false, true] {
                    picker.set_preview(modal);
                    picker.render(size, &mut fonts);
                    let has = |target| picker.hits.iter().any(|(_, t)| *t == target);
                    assert_eq!(has(Apply), saved);
                    assert_eq!(has(Download), !saved);
                    assert_eq!(has(Back), modal);
                    assert_eq!(has(Preview), !modal);
                    assert!(has(Folder));
                    for (rect, target) in &picker.hits {
                        let (x, y, w, h) = *rect;
                        assert!(
                            x >= 0. && y >= 0. && x + w <= size.0 as f32 && y + h <= size.1 as f32
                        );
                        assert_eq!(picker.hit(x + w / 2., y + h / 2.), Some(*target));
                    }
                }
            }
        }
        assert_eq!(picker.key(KeyPress::plain(Key::Escape)), Back);
        picker.busy = true;
        picker.cancellable = true;
        assert_eq!(picker.key(KeyPress::plain(Key::Escape)), Cancel);
        assert_eq!(picker.key(KeyPress::plain(Key::Return)), Ignore);
    }

    #[test]
    fn catalog_and_sources_fit_and_are_keyboard_accessible() {
        let mut fonts = Fonts::new("Inter");
        let mut picker = page();
        for size in [MIN, SIZE] {
            for connected in [false, true] {
                picker.connected = connected;
                picker.selected = Some(1);
                for sources in [false, true] {
                    picker.sources = sources;
                    picker.render(size, &mut fonts);
                    for (r, target) in &picker.hits {
                        let (x, y, w, h) = *r;
                        assert!(
                            x >= 0. && y >= 0. && x + w <= size.0 as f32 && y + h <= size.1 as f32,
                            "{r:?} {target:?}"
                        );
                        assert_eq!(picker.hit(x + w * 0.5, y + h * 0.5), Some(*target));
                    }
                    let has = |target| picker.hits.iter().any(|(_, t)| *t == target);
                    assert!(has(Downloads) && has(Sources));
                    assert!(super::Category::LIST.into_iter().all(|c| has(Category(c))));
                    assert_eq!(has(GetKey), sources && !connected);
                    assert_eq!(has(Forget), sources && connected);
                    assert_eq!(has(Site) && has(EnterKey), sources);
                    assert_eq!(
                        has(Download)
                            && has(Preview)
                            && !has(Apply)
                            && has(Credit(5))
                            && has(Tile(5))
                            && has(Search),
                        !sources
                    );
                    assert!(!has(Credit(0)));
                }
                assert_eq!(picker.key(KeyPress::plain(Key::Escape)), Redraw);
                assert!(!picker.sources);
                assert_eq!(picker.selected, Some(1));
                assert_eq!(picker.click(56., 69.), Category(super::Category::All));
                picker.reset();
                assert_eq!(picker.click(56., 69.), Category(super::Category::All));
                picker = page();
            }
        }
    }
}
