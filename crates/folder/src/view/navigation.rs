//! Only the foreground tab has a watcher and a directory listing.
//! The remaining tabs hold paths and navigation history.
use super::*;
use mimshel_core::i18n::t;
use std::cell::RefCell;

pub enum Preview {
    Image(Pixmap),
    Text(String),
    Unavailable,
}

#[derive(Default)]
pub(super) struct Position {
    selected: std::collections::HashMap<PathBuf, Option<FileId>>,
    anchor: Option<PathBuf>,
    scroll: f32,
    at_bottom: bool,
}

struct Tab {
    id: u64,
    dir: PathBuf,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    position: Position,
    search: String,
    hidden: bool,
    sort: Sort,
    layout: Layout,
}

#[derive(Default)]
pub(super) struct Navigation {
    pub(super) crumbs: RefCell<Vec<(f32, f32, PathBuf)>>,
    pub(super) show: bool,
    pub(super) picture: Option<(PathBuf, Preview)>,
    id: u64,
    serial: u64,
    pub(super) pending: Option<Position>,
    left: Vec<Tab>,
    right: Vec<Tab>,
}

const TABS: f32 = 35.0;
impl FolderView {
    pub fn tab_id(&self) -> u64 {
        self.nav.id
    }

    pub fn has_tab(&self, id: u64) -> bool {
        self.nav.id == id
            || self
                .nav
                .left
                .iter()
                .chain(&self.nav.right)
                .any(|t| t.id == id)
    }

    fn save_tab(&mut self) -> Tab {
        Tab {
            id: self.nav.id,
            sort: self.sort,
            search: std::mem::take(&mut self.search),
            layout: self.layout,
            hidden: self.show_hidden,
            dir: self.dir.clone(),
            back: std::mem::take(&mut self.back),
            forward: std::mem::take(&mut self.forward),
            position: self.nav.pending.take().unwrap_or_else(|| Position {
                selected: self
                    .selected_entries()
                    .map(|item| (item.path.clone(), item.id))
                    .collect(),
                anchor: self
                    .anchor
                    .and_then(|i| self.items.get(i))
                    .map(|item| item.path.clone()),
                scroll: self.scroll,
                at_bottom: self.scroll > 0.0 && self.scroll >= self.max_scroll() - 0.5,
            }),
        }
    }

    fn restore_tab(&mut self, tab: Tab) -> Action {
        self.entered();
        self.dir = tab.dir;
        self.back = tab.back;
        self.forward = tab.forward;
        self.nav.id = tab.id;
        self.search = tab.search;
        self.sort = tab.sort;
        self.layout = tab.layout;
        self.show_hidden = tab.hidden;
        self.nav.pending = Some(tab.position);
        Action::Load
    }

    pub(super) fn restore_position(&mut self) {
        let Some(pending) = self.nav.pending.take() else {
            return;
        };
        if !pending.selected.is_empty() {
            self.selected = self
                .items
                .iter()
                .enumerate()
                .filter_map(|(i, item)| {
                    pending
                        .selected
                        .get(&item.path)
                        .is_some_and(|id| *id == item.id)
                        .then_some(i)
                })
                .collect();
        }
        self.anchor = pending.anchor.and_then(|path| self.index_of(&path));
        // The tab strip changes the viewport height when a second tab opens.
        self.scroll = if pending.at_bottom {
            self.max_scroll()
        } else {
            pending.scroll.min(self.max_scroll())
        };
    }

    pub fn new_tab(&mut self) -> Action {
        let here = self.save_tab();
        self.nav.left.push(here);
        self.nav.serial += 1;
        self.nav.id = self.nav.serial;
        self.entered();
        Action::Load
    }

    pub(super) fn close_tab(&mut self) -> Action {
        match self.nav.right.pop().or_else(|| self.nav.left.pop()) {
            Some(tab) => self.restore_tab(tab),
            None => Action::Close,
        }
    }

    fn tab_count(&self) -> usize {
        1 + self.nav.left.len() + self.nav.right.len()
    }
    pub(super) fn cycle_tab(&mut self, prev: bool) -> Action {
        let n = self.tab_count();
        self.switch_tab((self.nav.left.len() + if prev { n - 1 } else { 1 }) % n)
    }
    fn switch_tab(&mut self, i: usize) -> Action {
        if i == self.nav.left.len() || i >= self.tab_count() {
            return Action::Nothing;
        }
        let mut old = self.save_tab();
        while self.nav.left.len() > i {
            self.nav.right.push(old);
            old = self.nav.left.pop().expect("target index checked");
        }
        while self.nav.left.len() < i {
            self.nav.left.push(old);
            old = self.nav.right.pop().expect("target index checked");
        }
        self.restore_tab(old)
    }

    pub(super) fn files_top(&self) -> f32 {
        TOOLBAR_H + if self.tab_count() > 1 { TABS } else { 0.0 }
    }
    fn tab_layout(&self) -> (usize, usize, f32) {
        let w = (self.size.0 - SIDEBAR_W - 12.0).max(1.0);
        let count = ((w / 105.0) as usize).max(1).min(self.tab_count());
        let first = self
            .nav
            .left
            .len()
            .saturating_sub(count / 2)
            .min(self.tab_count() - count);
        (first, count, (w / count as f32).min(236.0))
    }
    pub(super) fn tab_click(&mut self, x: f32, y: f32, button: u8) -> Option<Action> {
        if self.tab_count() == 1 || x < SIDEBAR_W || !(TOOLBAR_H..self.files_top()).contains(&y) {
            return None;
        }
        let (first, count, w) = self.tab_layout();
        if button == 4 || button == 5 {
            return Some(self.cycle_tab(button == 4));
        }
        let offset = x - SIDEBAR_W - 6.0;
        if offset < 0.0 || offset >= w * count as f32 {
            return Some(Action::Nothing);
        }
        let i = first + (offset / w) as usize;
        if button == 2 || (button == 1 && offset % w > w - 26.0) {
            let active = self.nav.left.len();
            if i == active {
                return Some(self.close_tab());
            }
            if i < active {
                self.nav.left.remove(i);
            } else {
                self.nav.right.remove(self.tab_count() - 1 - i);
            }
            return Some(Action::Redraw);
        }
        Some(if button == 1 {
            self.switch_tab(i)
        } else {
            Action::Nothing
        })
    }
    pub(super) fn draw_tabs(&self, pm: &mut Canvas, fonts: &mut Fonts) {
        if self.tab_count() == 1 {
            return;
        }
        fill(
            pm,
            (SIDEBAR_W, TOOLBAR_H, self.size.0 - SIDEBAR_W, TABS),
            theme().panel(),
        );
        let (first, count, w) = self.tab_layout();
        let dirs = self
            .nav
            .left
            .iter()
            .map(|t| &t.dir)
            .chain(std::iter::once(&self.dir))
            .chain(self.nav.right.iter().rev().map(|t| &t.dir));
        for (i, p) in dirs.skip(first).take(count).enumerate() {
            let x = SIDEBAR_W + 6.0 + i as f32 * w;
            let active = first + i == self.nav.left.len();
            if active {
                fill_rounded(
                    pm,
                    (x, TOOLBAR_H + 3.0, w - 3.0, 28.0),
                    7.0,
                    theme().selected(),
                );
            }
            let name = p.file_name().unwrap_or(p.as_os_str()).to_string_lossy();
            fonts.draw(
                pm,
                &name,
                &side_style(),
                x + 9.0,
                TOOLBAR_H + 9.0,
                Some((w - 38.0).max(1.0)),
            );
            fonts.draw(pm, "×", &side_style(), x + w - 21.0, TOOLBAR_H + 8.0, None);
        }
    }

    pub(super) fn draw_crumbs(
        &self,
        pm: &mut Canvas,
        fonts: &mut Fonts,
        tx: f32,
        ty: f32,
        room: f32,
    ) {
        let mut hit = self.nav.crumbs.borrow_mut();
        hit.clear();
        let sep = "  ›  ";
        let gap = fonts.measure(sep, &path_style());
        let mut parts = Vec::new();
        let mut used = 0.0;
        for path in self.dir.ancestors() {
            let home = path == self.home && path.is_absolute();
            let name = if home {
                "~".to_owned()
            } else {
                path.file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            };
            let width = fonts.measure(&name, &path_style());
            let cost = width + if parts.is_empty() { 0.0 } else { gap };
            if !parts.is_empty() && used + cost > room {
                if used + gap + 16.0 < room {
                    parts.push((path, "…".into(), 16.0))
                }
                break;
            }
            parts.push((path, name, width));
            used += cost;
            if home {
                break;
            }
        }
        let mut x = tx;
        for (path, name, width) in parts.into_iter().rev() {
            let last = path == self.dir;
            let style = Style {
                color: if last { theme().text() } else { theme().link() },
                ..path_style()
            };
            fonts.draw(pm, &name, &style, x, ty, Some((tx + room - x).max(1.0)));
            if !last {
                hit.push((x - 2.0, x + width + 2.0, path.to_owned()));
                x += width;
                fonts.draw(pm, sep, &status_style(), x, ty, None);
                x += gap;
            }
        }
    }
    pub(super) fn preview_rect(&self) -> Rect {
        let (x, y, w, h) = self.search_rect();
        (x - w - 2.0, y, w, h)
    }
    pub(super) fn draw_tools(&self, pm: &mut Canvas, fonts: &mut Fonts) {
        let (x, y, w, h) = self.preview_rect();
        if self.nav.show || self.hover == Hit::Preview {
            fill_rounded(pm, (x, y, w, h), 6.0, theme().selected())
        }
        let c = if self.nav.show {
            theme().link()
        } else {
            theme().text()
        };
        stroke(pm, (x + 6.0, y + 7.0, 16.0, 14.0), c);
        fill(pm, (x + 16.0, y + 7.0, 1.5, 14.0), c);
        let rect = Self::button_rect(4);
        if self.hover == Hit::NewTab {
            fill_rounded(pm, rect, 6.0, theme().hover());
        }
        let style = Style {
            size: 20.0,
            ..side_style()
        };
        fonts.draw(pm, "+", &style, rect.0 + 6.0, rect.1 + 1.0, None);
    }

    pub(super) fn preview_width(&self) -> f32 {
        if self.nav.show {
            (self.size.0 * 0.29).clamp(180.0, 325.0)
        } else {
            0.0
        }
    }
    pub(super) fn toggle_preview(&mut self) -> Action {
        self.nav.show = !self.nav.show;
        if !self.nav.show {
            self.nav.picture = None
        }
        self.scroll = self.scroll.min(self.max_scroll());
        if let Some(&i) = self.selected.last() {
            self.ensure_visible(i)
        }
        Action::Redraw
    }
    fn preview_item(&self) -> Option<&Item> {
        if self.nav.show
            && let [i] = self.selected.as_slice()
        {
            self.items.get(*i)
        } else {
            None
        }
    }
    pub fn preview_request(&self) -> Option<&Path> {
        let item = self.preview_item()?;
        if item.kind != Kind::File || self.nav.picture.as_ref().is_some_and(|p| p.0 == item.path) {
            return None;
        }
        Some(&item.path)
    }
    pub fn set_preview(&mut self, path: PathBuf, picture: Preview) -> bool {
        if self.preview_request() != Some(&path) {
            return false;
        }
        self.nav.picture = Some((path, picture));
        true
    }
    pub(super) fn draw_preview(&self, pm: &mut Canvas, fonts: &mut Fonts) {
        let w = self.preview_width();
        if w == 0.0 {
            return;
        }
        let x = self.size.0 - w;
        let y = self.files_top();
        let h = self.size.1 - y;
        fill(pm, (x, y, w, h), theme().panel());
        fill(pm, (x, y, 1.0, h), theme().line());
        let left = x + 15.0;
        let room = w - 30.0;
        let item = self.preview_item();
        let name = item.map_or_else(|| t(self.language, "folder.preview"), |i| i.name.as_str());
        fonts.draw(
            pm,
            name,
            &Style {
                weight: 600,
                ..label_style()
            },
            left,
            y + 18.0,
            Some(room),
        );
        let Some(item) = item else { return };
        if item.kind == Kind::File {
            fonts.draw(
                pm,
                &human_size(self.language, item.size),
                &status_style(),
                left,
                y + 41.0,
                Some(room),
            );
        }
        let top = y + 71.0;
        match self
            .nav
            .picture
            .as_ref()
            .filter(|(p, _)| p == &item.path)
            .map(|p| &p.1)
        {
            Some(Preview::Image(img)) => {
                let side = room.min((h - 88.0).max(1.0));
                draw_pixmap(pm, img, left + (room - side) * 0.5, top, side)
            }
            Some(Preview::Text(text)) => {
                fill_rounded(
                    pm,
                    (left - 3.0, top - 5.0, room + 6.0, h - 82.0),
                    8.0,
                    theme().bg(),
                );
                let mut ty = top + 8.0;
                let width = room - 18.0;
                for line in text.lines().take(80) {
                    let heading = line.starts_with('#');
                    let style = if heading {
                        Style {
                            size: 16.0,
                            weight: 600,
                            ..label_style()
                        }
                    } else {
                        label_style()
                    };
                    let mut row = String::new();
                    let mut used = 0.0;
                    for word in line.trim_start_matches('#').split_whitespace().take(128) {
                        let needed = fonts.measure(word, &style) + fonts.measure(" ", &style);
                        if !row.is_empty() && used + needed > width {
                            fonts.draw(pm, &row, &style, left + 9.0, ty, Some(width));
                            row.clear();
                            used = 0.0;
                            ty += style.line_height() + 3.0;
                            if ty + style.line_height() > self.size.1 - 20.0 {
                                return;
                            }
                        }
                        if !row.is_empty() {
                            row.push(' ')
                        }
                        row.push_str(word);
                        used += needed;
                    }
                    fonts.draw(pm, &row, &style, left + 9.0, ty, Some(width));
                    ty += style.line_height() + 8.0;
                    if ty + 22.0 > self.size.1 - 20.0 {
                        return;
                    }
                }
            }
            _ => {
                let text = if self.preview_request().is_some() {
                    "…"
                } else {
                    t(self.language, "folder.no_preview")
                };
                fonts.draw(pm, text, &status_style(), left, top, Some(room));
            }
        }
    }
}
