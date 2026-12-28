//! Окно папки без X: где что нарисовано, что под указателем, выделение,
//! прокрутка, история «назад/вперёд», строка пути и поиск, клавиши — и
//! картинка окна целиком.
//!
//! Раскладка, как в Thunar: сверху кнопки ‹ › ↑ ⌂, строка с путём и кнопка
//! поиска; слева «Места» и «Устройства»; справа значки строками слева
//! направо (папки — первыми); внизу — сколько папок и файлов, их размер и
//! свободное место. Всё в точках; холст сам переводит в пиксели.

use mimshel_core::theme::current as theme;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use mimshel_core::input::{Key, KeyPress, latin};
use mimshel_desktop::files::{FileId, Item, Kind};
use mimshel_desktop::icon_grid::label_lines;
use mimshel_icons::Icons;
use mimshel_render::Canvas;
use mimshel_text::{Fonts, Style};
use mimshel_widgets::field::{Edit, TextField};
use mimshel_widgets::shape::{paint, rounded};
use tiny_skia::{FillRule, FilterQuality, Pixmap, PixmapPaint, Transform};

use crate::places::{Place, Section};
mod batch;
pub use batch::{BatchRename, RenameStep};
mod navigation;
pub use navigation::Preview;

/// Размер окна при открытии и наименьший.
pub const DEFAULT_SIZE: (u32, u32) = (900, 560);
pub const MIN_SIZE: (u32, u32) = (560, 320);

const TOOLBAR_H: f32 = 52.0;
const SIDEBAR_W: f32 = 184.0;
const STATUS_H: f32 = 30.0;
/// Клетка значка (ширина растягивается, чтобы строка заполняла окно).
const LIST_HEADER_H: f32 = 30.0;
const LIST_ICON: u32 = 20;
const LIST_NAME_X: f32 = 38.0;
const SIZE_COLUMN: f32 = 104.0;
const DATE_COLUMN: f32 = 170.0;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Column {
    #[default]
    Name,
    Size,
    Modified,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Sort {
    by: Column,
    descending: bool,
}
/// Картинка значка файла.
pub const ICON: u32 = 56;
const PAD: f32 = 10.0;
const ICON_TOP: f32 = 8.0;
const LABEL_TOP: f32 = ICON_TOP + ICON as f32 + 6.0;
/// Боковая панель: строка места и заголовок раздела.
const HEADING_H: f32 = 30.0;
const SIDE_TOP: f32 = TOOLBAR_H + 4.0;
/// Кнопки ‹ › ↑ ⌂ и поиск на панели.
const BUTTON: f32 = 28.0;
const BUTTONS_X: f32 = 15.0;
const BUTTON_GAP: f32 = 4.0;
const BUTTONS: usize = 4;
const SIDE_ICON: u32 = 16;
/// Колёсико мыши — на столько точек.
const SCROLL_STEP: f32 = 56.0;
const DOUBLE_CLICK: Duration = Duration::from_millis(450);
const DRAG_START: f32 = 5.0;
const TYPE_AGAIN: Duration = Duration::from_millis(1000);

// Cool graphite surfaces keep the icon theme and active selection prominent.
/// The scrollbar: thin, wide under the pointer or while dragged, and how
/// far from the right edge it reacts to the pointer.
const SB_THIN: f32 = 5.0;
const SB_WIDE: f32 = 9.0;
const SB_HIT: f32 = 16.0;

fn label_style() -> Style {
    Style {
        size: 13.0,
        color: theme().text(),
        weight: 400,
    }
}
fn side_style() -> Style {
    Style {
        size: 13.0,
        color: theme().text(),
        weight: 400,
    }
}
fn heading_style() -> Style {
    Style {
        size: 12.0,
        color: theme().muted(),
        weight: 600,
    }
}
fn path_style() -> Style {
    Style {
        size: 13.0,
        color: theme().text(),
        weight: 400,
    }
}
fn placeholder_style() -> Style {
    Style {
        color: theme().muted(),
        ..path_style()
    }
}
fn status_style() -> Style {
    Style {
        size: 12.0,
        color: theme().muted(),
        weight: 400,
    }
}
fn empty_style() -> Style {
    Style {
        size: 14.0,
        color: theme().muted(),
        weight: 500,
    }
}

/// Прямоугольник в точках окна: (x, y, ширина, высота).
pub type Rect = (f32, f32, f32, f32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Grid,
    List,
}

/// What is under the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Back,
    Forward,
    Up,
    Home,
    /// Строка пути (щелчок — ввести путь).
    PathField,
    Preview,
    NewTab,
    Layout(Layout),
    Search,
    Place(usize),
    /// Кнопка ⏏ у подключённого диска.
    Eject(usize),
    Item(usize),
    /// Пустое место среди значков.
    Empty,
    Nothing,
}

/// Что сделать службе после события.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Nothing,
    Redraw,
    LayoutChanged(Layout),
    /// Перешли в другую папку: прочитать её и следить за ней.
    Load,
    /// Открыть программами (ярлык — запустить).
    Open(Vec<Item>),
    /// Меню по правому щелчку в точке окна: на значке или на пустом месте.
    Menu {
        x: f32,
        y: f32,
        target: Hit,
    },
    /// Начали тащить выделенные значки; дальше — где указатель и где
    /// отпустили (в точках окна).
    DragStart,
    DragMove {
        x: f32,
        y: f32,
    },
    Drop {
        x: f32,
        y: f32,
    },
    Rename(PathBuf),
    BatchRename,
    Trash(Vec<PathBuf>),
    Copy(Vec<PathBuf>),
    Cut(Vec<PathBuf>),
    Paste,
    CopyText(String),
    PasteText,
    CheckAddress {
        request: u64,
        path: PathBuf,
    },
    NewFolder,
    NewWindow,
    TogglePin,
    Undo,
    Close,
    /// Извлечь подключённый диск.
    Eject(PathBuf),
    /// Mount a phone or camera (its gvfs location), then open it.
    Mount(String),
    /// Показать или спрятать скрытые файлы (Ctrl+H) — прочитать папку заново.
    ToggleHidden,
}

/// Что вводят в строке вверху.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Input {
    /// Путь к папке (Ctrl+L или щелчок по строке пути).
    Path,
    /// Поиск в папке (Ctrl+F или кнопка поиска): показываются только файлы,
    /// в имени которых есть набранное.
    Search,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AddressState {
    Editing,
    Checking(u64),
    Error(&'static str),
}

/// Нажатие кнопки мыши на значке.
struct Press {
    index: usize,
    at: (f32, f32),
    dragging: bool,
    /// Нажали на один из нескольких выделенных: не потащили — останется он.
    collapse: bool,
}

/// Строка боковой панели.
#[derive(Debug, Clone, Copy, PartialEq)]
enum SideRow {
    Heading(Section),
    Place(usize),
}

/// Keep the scanner's items once. Filtering only changes the mapping from
/// screen positions to the original listing, never the path or icon buffers.
#[derive(Default)]
struct VisibleItems {
    all: Vec<Item>,
    order: Vec<usize>,
    sorted: Vec<usize>,
    folded: Vec<String>,
    // Only callers that explicitly need a contiguous filtered slice pay for it.
    slice: std::sync::OnceLock<Vec<Item>>,
}

impl VisibleItems {
    // The scanner already returns folders first, each group sorted by
    // name. Keep that order for ties and avoid re-sorting on each keystroke.
    fn sort(&mut self, sort: Sort) {
        self.sorted.clear();
        if sort == Sort::default() {
            return;
        }
        self.sorted.extend(0..self.all.len());
        self.sorted.sort_by(|&a, &b| {
            let (left, right) = (&self.all[a], &self.all[b]);
            (left.kind != Kind::Folder)
                .cmp(&(right.kind != Kind::Folder))
                .then_with(|| {
                    let order = match sort.by {
                        Column::Name => a.cmp(&b),
                        Column::Size => left.size.cmp(&right.size),
                        Column::Modified => left
                            .id
                            .map(|v| v.modified)
                            .cmp(&right.id.map(|v| v.modified)),
                    };
                    if sort.descending {
                        order.reverse()
                    } else {
                        order
                    }
                })
        });
    }

    fn filter(&mut self, search: &str) {
        self.slice.take();
        self.order.clear();
        if self.sorted.is_empty() {
            self.order.extend(0..self.all.len());
        } else {
            self.order.extend_from_slice(&self.sorted);
        }
        if search.is_empty() {
            return;
        }
        let needle = search.to_lowercase();
        if self.folded.is_empty() {
            self.folded = self
                .all
                .iter()
                .map(|item| item.name.to_lowercase())
                .collect();
        }
        self.order.retain(|&i| self.folded[i].contains(&needle));
    }

    fn len(&self) -> usize {
        self.order.len()
    }
    fn is_empty(&self) -> bool {
        self.order.is_empty()
    }
    fn get(&self, i: usize) -> Option<&Item> {
        self.order.get(i).map(|&j| &self.all[j])
    }
    fn iter(&self) -> impl Iterator<Item = &Item> {
        self.order.iter().map(|&i| &self.all[i])
    }
    fn as_slice(&self) -> &[Item] {
        if self.sorted.is_empty() && self.len() == self.all.len() {
            &self.all
        } else {
            self.slice.get_or_init(|| self.iter().cloned().collect())
        }
    }
}

impl std::ops::Index<usize> for VisibleItems {
    type Output = Item;
    fn index(&self, i: usize) -> &Item {
        &self.all[self.order[i]]
    }
}

pub struct FolderView {
    nav: navigation::Navigation,
    dir: PathBuf,
    home: PathBuf,
    /// Все файлы папки и те, что видны (с поиском — только подходящие).
    items: VisibleItems,
    places: Vec<Place>,
    /// Особые папки (Документы, Загрузки…) — своими значками.
    special: Vec<(PathBuf, &'static str)>,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    size: (f32, f32),
    scroll: f32,
    layout: Layout,
    sort: Sort,
    side_scroll: f32,
    /// Выделенные (по возрастанию) и с какого начинать выделение с Shift.
    selected: Vec<usize>,
    anchor: Option<usize>,
    hover: Hit,
    press: Option<Press>,
    /// Рамка выделения в точках окна: где начали и где указатель.
    band: Option<((f32, f32), (f32, f32))>,
    /// Папка под переносимыми файлами — подсвечена.
    drop_target: Option<usize>,
    /// Значок, который переименовывают: подпись не рисуется (поверх — поле).
    renaming: Option<PathBuf>,
    pending_renames: std::collections::HashSet<PathBuf>,
    /// Список папки прочитан (до того — не «Папка пуста»).
    loaded: bool,
    read_error: Option<std::io::ErrorKind>,
    /// Свободное место на диске папки, байт.
    free: Option<u64>,
    show_hidden: bool,
    /// Строка вверху: что вводят и поле; текст поиска остаётся и после ввода.
    input: Option<(Input, TextField)>,
    address_state: AddressState,
    next_request: u64,
    search: String,
    last_click: Option<(usize, Instant)>,
    typed: String,
    typed_at: Instant,
    /// Выделить, когда появится в списке (создан или переименован; после
    /// «назад» — папка, из которой вышли).
    pending_select: Option<PathBuf>,
    /// Interface language for title/status/sidebar headings.
    /// Default is Russian (upstream behaviour); the app layer sets it
    /// from config via `set_language`.
    language: mimshel_core::i18n::Language,
    /// The scrollbar thumb is being dragged: where in it the pointer took it.
    sb_drag: Option<f32>,
    /// The pointer is over the scrollbar (drawn wide).
    sb_hover: bool,
}

impl FolderView {
    pub fn new(dir: PathBuf, places: Vec<Place>, (w, h): (u32, u32)) -> FolderView {
        FolderView {
            nav: navigation::Navigation::default(),
            dir,
            home: PathBuf::from(std::env::var_os("HOME").unwrap_or_default()),
            items: VisibleItems::default(),
            places,
            special: Vec::new(),
            back: Vec::new(),
            forward: Vec::new(),
            size: (w as f32, h as f32),
            scroll: 0.0,
            layout: Layout::Grid,
            sort: Sort::default(),
            side_scroll: 0.0,
            selected: Vec::new(),
            anchor: None,
            hover: Hit::Nothing,
            press: None,
            band: None,
            sb_drag: None,
            sb_hover: false,
            drop_target: None,
            renaming: None,
            pending_renames: Default::default(),
            loaded: false,
            read_error: None,
            free: None,
            show_hidden: false,
            input: None,
            address_state: AddressState::Editing,
            next_request: 0,
            search: String::new(),
            last_click: None,
            typed: String::new(),
            typed_at: Instant::now(),
            pending_select: None,
            language: mimshel_core::i18n::Language::Ru,
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Заголовок окна — имя папки и программа, как у Thunar.
    pub fn title(&self) -> String {
        let name = match self.dir.file_name() {
            Some(n) => n.to_string_lossy().into_owned(),
            None => self.dir.display().to_string(),
        };
        format!(
            "{name} - {}",
            mimshel_core::i18n::t(self.language, "app.file_manager")
        )
    }

    /// Список папки уже прочитан.
    pub fn loaded(&self) -> bool {
        self.loaded
    }

    pub fn show_hidden(&self) -> bool {
        self.show_hidden
    }

    pub fn items(&self) -> &[Item] {
        self.items.as_slice()
    }

    pub fn set_places(&mut self, places: Vec<Place>) -> bool {
        if places == self.places {
            return false;
        }
        self.places = places;
        self.side_scroll = self.side_scroll.min(self.max_side_scroll());
        true
    }

    pub fn set_language(&mut self, lang: mimshel_core::i18n::Language) {
        self.language = lang;
    }

    pub fn set_special(&mut self, special: Vec<(PathBuf, &'static str)>) {
        self.special = special;
    }

    pub fn set_free(&mut self, free: Option<u64>) -> bool {
        std::mem::replace(&mut self.free, free) != free
    }

    pub fn selected_items(&self) -> Vec<Item> {
        self.selected
            .iter()
            .filter_map(|&i| self.items.get(i).cloned())
            .collect()
    }

    pub fn selected_entries(&self) -> impl ExactSizeIterator<Item = &Item> {
        self.selected.iter().map(|&i| &self.items[i])
    }

    pub fn item_count(&self) -> usize {
        self.items.len()
    }

    pub fn item(&self, index: usize) -> &Item {
        &self.items[index]
    }

    pub fn index_of(&self, path: &Path) -> Option<usize> {
        self.items.iter().position(|item| item.path == path)
    }

    pub fn selected_paths(&self) -> Vec<PathBuf> {
        self.selected
            .iter()
            .filter_map(|&i| self.items.get(i))
            .map(|item| item.path.clone())
            .collect()
    }

    /// Новый список файлов папки (сразу после перехода и после перемен).
    /// Выделение остаётся на тех же файлах.
    pub fn set_items(&mut self, items: Vec<Item>) {
        self.set_listing(items, None);
    }

    pub fn set_listing(&mut self, mut items: Vec<Item>, error: Option<std::io::ErrorKind>) {
        self.nav.picture = None;
        self.read_error = error;
        for item in &mut items {
            if let Some((_, icon)) = self.special.iter().find(|(p, _)| *p == item.path) {
                item.icons.insert(0, (*icon).to_string());
            }
        }
        self.loaded = true;
        self.drop_target = None;
        self.last_click = None;
        self.update_visible(Some(items));
        self.restore_position();
        if let Some(path) = self.pending_select.take() {
            let position = self.items.iter().position(|i| i.path == path);
            match position {
                Some(i) => {
                    self.select(Some(i));
                    self.ensure_visible(i);
                }
                None => self.pending_select = Some(path),
            }
        }
    }

    /// Видны файлы, в имени которых есть текст поиска (без учёта регистра).
    fn apply_search(&mut self) {
        self.update_visible(None);
    }

    fn update_visible(&mut self, listing: Option<Vec<Item>>) {
        // The Shift anchor follows its file; a number kept from the old
        // list pointed at another file or past the end of the new one.
        let anchor = self
            .anchor
            .and_then(|i| self.items.get(i))
            .map(|i| i.path.clone());
        let pressed = self
            .press
            .as_ref()
            .and_then(|p| self.items.get(p.index))
            .map(|i| i.path.clone());
        if let Some(all) = listing {
            let mut next = VisibleItems {
                all,
                ..Default::default()
            };
            next.sort(self.sort);
            next.filter(&self.search);
            if !self.selected.is_empty() {
                let keep: std::collections::HashSet<(&Path, Option<FileId>)> = self
                    .selected
                    .iter()
                    .filter_map(|&i| self.items.get(i))
                    .map(|item| (item.path.as_path(), item.id))
                    .collect();
                self.selected = next
                    .iter()
                    .enumerate()
                    .filter_map(|(i, item)| {
                        keep.contains(&(item.path.as_path(), item.id)).then_some(i)
                    })
                    .collect();
            }
            self.items = next;
        } else {
            // Search alone never changes the underlying indices.
            let mut selected = vec![false; self.items.all.len()];
            for &i in &self.selected {
                selected[self.items.order[i]] = true;
            }
            self.items.filter(&self.search);
            self.selected = self
                .items
                .order
                .iter()
                .enumerate()
                .filter_map(|(i, &source)| selected[source].then_some(i))
                .collect();
        }
        self.anchor = anchor.and_then(|a| self.items.iter().position(|i| i.path == a));
        // A refresh may land between button down and up. Keep the gesture
        // attached to the original path, including during a drag.
        if let Some(mut press) = self.press.take() {
            if let Some(index) = pressed.and_then(|p| self.items.iter().position(|i| i.path == p)) {
                press.index = index;
                self.press = Some(press);
            } else if press.collapse {
                self.select(None);
            }
        }
        self.scroll = self.scroll.min(self.max_scroll());
    }

    /// Выделить файл, когда он появится в списке.
    pub fn select_later(&mut self, path: PathBuf) {
        self.pending_select = Some(path);
    }

    pub fn reveal_created(&mut self, path: PathBuf) {
        if !self.search.is_empty() {
            self.input = None;
            self.search.clear();
            self.apply_search();
        }
        self.pending_select = None;
        if let Some(i) = self.index_of(&path) {
            self.select(Some(i));
            self.ensure_visible(i);
        } else {
            self.select_later(path);
        }
    }

    pub fn rename_started(&mut self, path: PathBuf) {
        self.pending_renames.insert(path);
    }

    pub fn rename_done(&mut self, path: &Path, target: Option<PathBuf>) {
        if !self.pending_renames.remove(path) {
            return;
        }
        if let Some(target) = target {
            // The watcher may already have delivered the new directory contents.
            let position = self.items.iter().position(|item| item.path == target);
            if let Some(i) = position {
                self.select(Some(i));
                self.ensure_visible(i);
            } else {
                self.select_later(target);
            }
        }
    }

    pub fn set_renaming(&mut self, path: Option<PathBuf>) {
        self.renaming = path;
    }

    pub fn set_size(&mut self, (w, h): (u32, u32)) -> bool {
        let size = (w as f32, h as f32);
        if size == self.size {
            return false;
        }
        self.size = size;
        self.side_scroll = self.side_scroll.min(self.max_side_scroll());
        self.scroll = self.scroll.min(self.max_scroll());
        true
    }

    /// Перейти в папку `path` (запоминается для «назад»).
    pub fn navigate(&mut self, path: PathBuf) -> Action {
        if path == self.dir {
            return Action::Nothing;
        }
        let old = std::mem::replace(&mut self.dir, path);
        self.back.push(old);
        self.forward.clear();
        self.entered();
        Action::Load
    }

    fn go_back(&mut self) -> Action {
        let Some(prev) = self.back.pop() else {
            return Action::Nothing;
        };
        let old = std::mem::replace(&mut self.dir, prev);
        self.forward.push(old.clone());
        self.entered();
        self.pending_select = Some(old).filter(|o| o.parent() == Some(&self.dir));
        Action::Load
    }

    fn go_forward(&mut self) -> Action {
        let Some(next) = self.forward.pop() else {
            return Action::Nothing;
        };
        let old = std::mem::replace(&mut self.dir, next);
        self.back.push(old);
        self.entered();
        Action::Load
    }

    /// В папку выше; выделена будет та, из которой вышли.
    fn go_up(&mut self) -> Action {
        let Some(parent) = self.dir.parent().map(Path::to_path_buf) else {
            return Action::Nothing;
        };
        let from = self.dir.clone();
        let action = self.navigate(parent);
        self.pending_select = Some(from);
        action
    }

    /// Только что перешли: список ещё не прочитан, поиск сброшен.
    fn entered(&mut self) {
        self.nav.crumbs.borrow_mut().clear();
        self.nav.pending = None;
        self.nav.picture = None;
        self.drop_target = None;
        self.renaming = None;
        self.typed.clear();
        self.last_click = None;
        self.sb_drag = None;
        self.free = None;
        self.pending_renames.clear();
        self.items = VisibleItems::default();
        self.selected.clear();
        self.anchor = None;
        self.scroll = 0.0;
        self.loaded = false;
        self.read_error = None;
        self.press = None;
        self.band = None;
        self.pending_select = None;
        self.hover = Hit::Nothing;
        self.input = None;
        self.address_state = AddressState::Editing;
        self.search.clear();
    }

    // ---- Раскладка ----

    /// Где значки: (x, y, ширина, высота).
    fn content(&self) -> Rect {
        let (w, h) = self.size;
        let top = self.files_top()
            + if self.layout == Layout::List {
                LIST_HEADER_H
            } else {
                0.0
            };
        (
            SIDEBAR_W,
            top,
            (w - SIDEBAR_W - self.preview_width()).max(1.0),
            (h - top - STATUS_H).max(1.0),
        )
    }

    fn columns(&self) -> usize {
        if self.layout == Layout::List {
            return 1;
        }
        let (_, _, cw, _) = self.content();
        (((cw - 2.0 * PAD) / theme().density(132.0, 114.0)).floor() as usize).max(1)
    }

    fn cell_h(&self) -> f32 {
        match self.layout {
            Layout::Grid => theme().density(112.0, 98.0),
            Layout::List => theme().density(34.0, 28.0),
        }
    }

    pub fn change_layout(&mut self, layout: Layout) -> Action {
        if layout == self.layout {
            return Action::Redraw;
        }
        let first = ((self.scroll / self.cell_h()).floor() as usize) * self.columns();
        self.layout = layout;
        self.scroll = ((first / self.columns()) as f32 * self.cell_h()).min(self.max_scroll());
        if let Some(i) = self.selected.last().copied() {
            self.ensure_visible(i);
        }
        self.press = None;
        self.band = None;
        self.sb_drag = None;
        self.sb_hover = false;
        self.hover = Hit::Nothing;
        self.last_click = None;
        Action::LayoutChanged(layout)
    }

    fn cell_w(&self) -> f32 {
        let (_, _, cw, _) = self.content();
        ((cw - 2.0 * PAD) / self.columns() as f32).max(theme().density(132.0, 114.0).min(cw))
    }

    fn max_scroll(&self) -> f32 {
        let rows = self.items.len().div_ceil(self.columns());
        let (_, _, _, ch) = self.content();
        (2.0 * PAD + rows as f32 * self.cell_h() - ch).max(0.0)
    }

    /// Клетка значка `i` в точках окна (с учётом прокрутки).
    pub fn cell(&self, i: usize) -> Rect {
        let (cx, cy, _, _) = self.content();
        let cols = self.columns();
        let cw = self.cell_w();
        let (col, row) = (i % cols, i / cols);
        (
            cx + PAD + col as f32 * cw,
            cy + PAD + row as f32 * self.cell_h() - self.scroll,
            cw,
            self.cell_h(),
        )
    }

    /// Place the rename editor over the centered grid label or the list's name column.
    pub fn rename_origin(&self, i: usize, editor_width: f32) -> (f32, f32) {
        let (x, y, w, _) = self.cell(i);
        match self.layout {
            Layout::Grid => (x + (w - editor_width) / 2.0, y + LABEL_TOP - 3.0),
            Layout::List => (
                (x + LIST_NAME_X - 4.0).min(self.size.0 - editor_width),
                y + (theme().density(34.0, 28.0) - label_style().line_height()) / 2.0 - 3.0,
            ),
        }
    }

    /// Где значок виден: картинка и две строки подписи.
    fn item_rect(&self, i: usize) -> Rect {
        let (x, y, w, h) = self.cell(i);
        if self.layout == Layout::List {
            return (x, y, w, h);
        }
        (
            x + 4.0,
            y + ICON_TOP - 4.0,
            w - 8.0,
            LABEL_TOP - ICON_TOP + 4.0 + 2.0 * label_style().line_height() + 4.0,
        )
    }

    fn in_content(&self, x: f32, y: f32) -> bool {
        let (cx, cy, cw, ch) = self.content();
        x >= cx && x < cx + cw && y >= cy && y < cy + ch
    }

    /// Значок под точкой: картинка или подпись, не вся клетка.
    pub fn item_at(&self, x: f32, y: f32) -> Option<usize> {
        if !self.in_content(x, y) {
            return None;
        }
        let (cx, cy, _, _) = self.content();
        let col = ((x - cx - PAD) / self.cell_w()).floor();
        let row = ((y - cy - PAD + self.scroll) / self.cell_h()).floor();
        if col < 0.0 || row < 0.0 || col as usize >= self.columns() {
            return None;
        }
        let i = row as usize * self.columns() + col as usize;
        if i >= self.items.len() {
            return None;
        }
        let (ix, iy, iw, ih) = self.item_rect(i);
        (x >= ix && x < ix + iw && y >= iy && y < iy + ih).then_some(i)
    }

    fn button_rect(n: usize) -> Rect {
        (
            BUTTONS_X + n as f32 * (BUTTON + BUTTON_GAP),
            (TOOLBAR_H - BUTTON) / 2.0,
            BUTTON,
            BUTTON,
        )
    }

    /// Строка пути и кнопка поиска справа от неё.
    fn field_rect(&self) -> Rect {
        let (_, y, _, h) = Self::button_rect(0);
        let x = SIDEBAR_W + PAD;
        (
            x,
            y,
            (self.layout_rect(Layout::Grid).0 - x - PAD).max(1.0),
            h,
        )
    }

    fn layout_rect(&self, layout: Layout) -> Rect {
        let (sx, y, _, h) = self.search_rect();
        let start = sx - 12.0 - 3.0 * BUTTON;
        (
            start + if layout == Layout::List { BUTTON } else { 0.0 },
            y,
            BUTTON,
            h,
        )
    }

    fn search_rect(&self) -> Rect {
        let (_, y, _, h) = Self::button_rect(0);
        (self.size.0 - BUTTON - 8.0, y, BUTTON, h)
    }

    /// Строки боковой панели и где каждая начинается.
    fn side_rows(&self) -> Vec<(f32, SideRow)> {
        let mut rows = Vec::new();
        let mut y = SIDE_TOP - self.side_scroll;
        let mut section = None;
        for (n, place) in self.places.iter().enumerate() {
            if section != Some(place.section) {
                if section.is_some() {
                    y += 6.0;
                }
                section = Some(place.section);
                rows.push((y, SideRow::Heading(place.section)));
                y += HEADING_H;
            }
            rows.push((y, SideRow::Place(n)));
            y += theme().density(30.0, 26.0);
        }
        rows
    }

    fn max_side_scroll(&self) -> f32 {
        self.side_rows().last().map_or(0.0, |(y, _)| {
            (y + self.side_scroll + theme().density(30.0, 26.0) + 6.0 - self.size.1).max(0.0)
        })
    }

    pub fn hit(&self, x: f32, y: f32) -> Hit {
        let inside = |(rx, ry, rw, rh): Rect| x >= rx && x < rx + rw && y >= ry && y < ry + rh;
        if y < TOOLBAR_H {
            let buttons = [Hit::Back, Hit::Forward, Hit::Up, Hit::Home];
            if let Some(n) = (0..BUTTONS).find(|&n| inside(Self::button_rect(n))) {
                return buttons[n];
            }
            if inside(self.field_rect()) {
                return Hit::PathField;
            }
            for layout in [Layout::Grid, Layout::List] {
                if inside(self.layout_rect(layout)) {
                    return Hit::Layout(layout);
                }
            }
            if inside(self.preview_rect()) {
                return Hit::Preview;
            }
            if inside(Self::button_rect(4)) {
                return Hit::NewTab;
            }
            if inside(self.search_rect()) {
                return Hit::Search;
            }
            return Hit::Nothing;
        }
        if x < SIDEBAR_W {
            for (ry, row) in self.side_rows() {
                if let SideRow::Place(n) = row
                    && y >= ry
                    && y < ry + theme().density(30.0, 26.0)
                {
                    let eject = self.places[n].removable && x >= SIDEBAR_W - 30.0;
                    return if eject { Hit::Eject(n) } else { Hit::Place(n) };
                }
            }
            return Hit::Nothing;
        }
        if !self.in_content(x, y) {
            return Hit::Nothing;
        }
        self.item_at(x, y).map_or(Hit::Empty, Hit::Item)
    }

    /// Папка под точкой (не из переносимых) — сюда упадут файлы.
    pub fn folder_at(&self, x: f32, y: f32, except_selected: bool) -> Option<usize> {
        self.item_at(x, y)
            .filter(|i| !(except_selected && self.selected.binary_search(i).is_ok()))
            .filter(|&i| self.items[i].kind == Kind::Folder)
    }

    /// Подсветить папку, куда упадут файлы (`None` — снять). `true` —
    /// поменялось, перерисовать.
    pub fn set_drop_target(&mut self, i: Option<usize>) -> bool {
        std::mem::replace(&mut self.drop_target, i) != i
    }

    /// Место в боковой панели под точкой (бросить файлы туда).
    pub fn place_at(&self, x: f32, y: f32) -> Option<&Path> {
        match self.hit(x, y) {
            // A place that is not mounted yet has a device, not a folder,
            // for its path: nothing can be dropped there.
            Hit::Place(n) => self
                .places
                .get(n)
                .filter(|p| p.removable || p.remote.is_none())
                .map(|p| p.path.as_path()),
            _ => None,
        }
    }

    // ---- Выделение ----

    fn select(&mut self, i: Option<usize>) {
        self.selected = i.into_iter().collect();
        self.anchor = i;
    }

    fn set_selection(&mut self, mut list: Vec<usize>) {
        list.sort_unstable();
        list.dedup();
        self.selected = list;
    }

    fn select_all(&mut self) {
        self.selected = (0..self.items.len()).collect();
    }

    fn ensure_visible(&mut self, i: usize) {
        let (_, cy, _, ch) = self.content();
        let (_, y, _, h) = self.cell(i);
        if y < cy {
            self.scroll -= cy - y + PAD;
        } else if y + h > cy + ch {
            self.scroll += y + h - (cy + ch) + PAD;
        }
        self.scroll = self.scroll.clamp(0.0, self.max_scroll());
    }

    pub fn scroll_by(&mut self, dy: f32) -> bool {
        let new = (self.scroll + dy).clamp(0.0, self.max_scroll());
        std::mem::replace(&mut self.scroll, new) != new
    }

    /// Открыть выделенное: папку — в этом же окне, остальное — программами.
    fn open_selected(&mut self) -> Action {
        let items = self.selected_items();
        if let Some(folder) = items.iter().find(|i| i.kind == Kind::Folder) {
            let path = folder.path.clone();
            return self.navigate(path);
        }
        if items.is_empty() {
            Action::Nothing
        } else {
            Action::Open(items)
        }
    }

    // ---- Строка пути и поиск ----

    fn start_input(&mut self, kind: Input) -> Action {
        let field = match kind {
            Input::Path => {
                let text = self.path_text();
                let n = text.chars().count();
                TextField::with_text(&text, n)
            }
            Input::Search => TextField::with_text(&self.search, 0),
        };
        self.address_state = AddressState::Editing;
        self.input = Some((kind, field));
        Action::Redraw
    }

    /// Путь папки, как в строке Thunar: с «/» на конце.
    fn path_text(&self) -> String {
        let s = self.dir.display().to_string();
        if s.ends_with('/') { s } else { format!("{s}/") }
    }

    pub fn copy_paths(&self) -> Action {
        let paths = self.selected_paths();
        let text = if paths.is_empty() {
            self.dir.display().to_string()
        } else {
            paths
                .iter()
                .map(|p| p.to_string_lossy())
                .collect::<Vec<_>>()
                .join("\n")
        };
        Action::CopyText(text)
    }

    pub fn paste_text(&mut self, text: &str) -> bool {
        let Some((kind, field)) = &mut self.input else {
            return false;
        };
        let text = text.trim_end_matches(['\r', '\n']);
        if text.is_empty() || text.contains(['\n', '\r', '\0']) {
            return false;
        }
        field.insert(text);
        self.address_state = AddressState::Editing;
        if *kind == Input::Search {
            self.search = field.text().to_owned();
            self.apply_search();
        }
        true
    }

    /// Перейти в адрес: у файла открыть родительскую папку и выделить его.
    fn submit_path(&mut self, text: &str) -> Action {
        let path = if text.starts_with("file://") {
            mimshel_core::uri::paths_of_uri_list(text)
                .into_iter()
                .next()
        } else if text == "~" {
            Some(self.home.clone())
        } else if let Some(suffix) = text.strip_prefix("~/") {
            Some(self.home.join(suffix))
        } else {
            (!text.is_empty()).then(|| self.dir.join(text))
        };
        let Some(path) = path else {
            self.address_state = AddressState::Error("folder.path_invalid");
            return Action::Redraw;
        };
        if matches!(self.address_state, AddressState::Checking(_)) {
            return Action::Nothing;
        }
        self.next_request = self.next_request.wrapping_add(1);
        self.address_state = AddressState::Checking(self.next_request);
        Action::CheckAddress {
            request: self.next_request,
            path,
        }
    }

    fn path_error(error: std::io::ErrorKind) -> &'static str {
        use std::io::ErrorKind;
        match error {
            ErrorKind::NotFound | ErrorKind::NotADirectory => "folder.path_missing",
            ErrorKind::PermissionDenied => "folder.path_denied",
            ErrorKind::TimedOut => "folder.path_timeout",
            _ => "folder.path_failed",
        }
    }

    pub fn address_checked(
        &mut self,
        request: u64,
        result: Result<crate::disk::Address, std::io::ErrorKind>,
    ) -> Action {
        if self.address_state != AddressState::Checking(request) {
            return Action::Nothing;
        }
        let crate::disk::Address { dir, file } = match result {
            Ok(address) => address,
            Err(error) => {
                self.address_state = AddressState::Error(Self::path_error(error));
                return Action::Redraw;
            }
        };
        self.input = None;
        self.address_state = AddressState::Editing;
        let action = self.navigate(dir);
        if let Some(file) = file {
            if file
                .file_name()
                .is_some_and(|n| n.as_encoded_bytes().starts_with(b"."))
            {
                self.show_hidden = true;
            }
            self.search.clear();
            self.select_later(file);
            return Action::Load;
        }
        if action == Action::Nothing {
            Action::Redraw
        } else {
            action
        }
    }

    /// Клавиша, пока вводят путь или поиск.
    fn input_key(&mut self, k: KeyPress) -> Action {
        let Some((kind, field)) = &mut self.input else {
            return Action::Nothing;
        };
        let kind = *kind;
        let edit = match k.key {
            Key::Char(c) if k.ctrl && !k.alt && !k.logo => match latin(c) {
                'l' if kind == Input::Search => return self.start_input(Input::Path),
                'a' | 'l' => {
                    field.select_all();
                    Edit::Moved
                }
                'c' if !field.selection().is_empty() => {
                    return Action::CopyText(field.selection().to_owned());
                }
                'x' if !field.selection().is_empty() => {
                    let text = field.selection().to_owned();
                    field.insert("");
                    self.address_state = AddressState::Editing;
                    if kind == Input::Search {
                        self.search = field.text().to_owned();
                        self.apply_search();
                    }
                    return Action::CopyText(text);
                }
                'v' => {
                    if matches!(self.address_state, AddressState::Checking(_)) {
                        self.address_state = AddressState::Editing;
                    }
                    return Action::PasteText;
                }
                _ => field.key(k),
            },
            Key::Escape => {
                self.input = None;
                self.address_state = AddressState::Editing;
                if kind == Input::Search && !self.search.is_empty() {
                    self.search.clear();
                    self.apply_search();
                }
                return Action::Redraw;
            }
            Key::Return if kind == Input::Path => {
                let text = field.text().to_owned();
                return self.submit_path(&text);
            }
            Key::Return => {
                self.input = None;
                self.address_state = AddressState::Editing;
                return Action::Redraw;
            }
            _ => field.key_with_selection(k),
        };
        if edit == Edit::Changed {
            self.address_state = AddressState::Editing;
            if kind == Input::Search {
                self.search = field.text().to_owned();
                self.apply_search();
            }
        }
        redraw_if(edit != Edit::Ignored)
    }

    // ---- Мышь ----

    /// Нажали кнопку мыши в точке окна (Ctrl, Shift — зажаты ли).
    pub fn press(&mut self, x: f32, y: f32, button: u8, ctrl: bool, shift: bool) -> Action {
        // Resolve wheel and middle clicks over the tabs before handling
        // scrolling in the file list. Keep mouse Back/Forward global.
        if matches!(button, 1..=5)
            && let Some(action) = self.tab_click(x, y, button)
        {
            return action;
        }
        if matches!(button, 4 | 5) && x < SIDEBAR_W && y >= TOOLBAR_H {
            let delta = if button == 4 {
                -SCROLL_STEP
            } else {
                SCROLL_STEP
            };
            let next = (self.side_scroll + delta).clamp(0.0, self.max_side_scroll());
            return redraw_if(std::mem::replace(&mut self.side_scroll, next) != next);
        }
        match button {
            4 => return redraw_if(self.scroll_by(-SCROLL_STEP)),
            5 => return redraw_if(self.scroll_by(SCROLL_STEP)),
            // Боковые кнопки мыши «назад» и «вперёд».
            8 => return self.go_back(),
            9 => return self.go_forward(),
            1 | 3 => {}
            _ => return Action::Nothing,
        }
        if button == 1
            && self.layout == Layout::List
            && (self.files_top()..self.files_top() + LIST_HEADER_H).contains(&y)
        {
            let (left, _, width, _) = self.content();
            if (left..left + width).contains(&x) {
                let from_right = left + width - PAD - x;
                let by = if from_right <= SIZE_COLUMN {
                    Column::Size
                } else if self.date_width() > 0.0 && from_right <= SIZE_COLUMN + DATE_COLUMN {
                    Column::Modified
                } else {
                    Column::Name
                };
                let descending = if self.sort.by == by {
                    !self.sort.descending
                } else {
                    by != Column::Name
                };
                self.sort = Sort { by, descending };
                self.items.sort(self.sort);
                self.update_visible(None);
                self.last_click = None;
                self.hover = Hit::Nothing;
                self.scroll = 0.0;
                return Action::Redraw;
            }
        }
        // The scrollbar: take the thumb and drag it; a press beside the
        // thumb brings it there first (as in macOS with «jump to here»).
        if button == 1
            && self.on_scrollbar(x, y)
            && let Some((_, top, bar_h)) = self.thumb()
        {
            let grab = if y >= top && y < top + bar_h {
                y - top
            } else {
                self.scroll_thumb_to(y - bar_h / 2.0);
                bar_h / 2.0
            };
            self.sb_drag = Some(grab);
            return Action::Redraw;
        }
        let hit = self.hit(x, y);
        if button == 1 && hit == Hit::PathField && self.input.is_none() && self.search.is_empty() {
            let dest = self
                .nav
                .crumbs
                .borrow()
                .iter()
                .find(|(l, r, _)| x >= *l && x < *r)
                .map(|(_, _, p)| p.clone());
            if let Some(dir) = dest {
                return self.navigate(dir);
            }
        }
        // Щелчок мимо строки ввода: путь — отменить, поиск — оставить.
        if self.input.is_some() && hit != Hit::PathField {
            self.input = None;
            self.address_state = AddressState::Editing;
        }
        if button == 3 {
            return match hit {
                Hit::PathField => {
                    if self.input.is_none() {
                        self.start_input(if self.search.is_empty() {
                            Input::Path
                        } else {
                            Input::Search
                        });
                    }
                    Action::Menu { x, y, target: hit }
                }
                Hit::Item(i) => {
                    if !self.selected.contains(&i) {
                        self.select(Some(i));
                    }
                    Action::Menu { x, y, target: hit }
                }
                Hit::Empty => {
                    self.select(None);
                    Action::Menu { x, y, target: hit }
                }
                _ => Action::Redraw,
            };
        }
        match hit {
            Hit::Layout(layout) => self.change_layout(layout),
            Hit::Preview => self.toggle_preview(),
            Hit::NewTab => self.new_tab(),
            Hit::Back => self.go_back(),
            Hit::Forward => self.go_forward(),
            Hit::Up => self.go_up(),
            Hit::Home => {
                let home = self.home.clone();
                self.navigate(home)
            }
            Hit::PathField => {
                if self.input.is_none() {
                    let kind = if self.search.is_empty() {
                        Input::Path
                    } else {
                        Input::Search
                    };
                    self.start_input(kind)
                } else {
                    Action::Nothing
                }
            }
            Hit::Search => {
                if self.search.is_empty() && self.input.is_none() {
                    self.start_input(Input::Search)
                } else {
                    self.input = None;
                    self.address_state = AddressState::Editing;
                    self.search.clear();
                    self.apply_search();
                    Action::Redraw
                }
            }
            Hit::Place(n) => {
                let place = &self.places[n];
                match &place.remote {
                    // A phone that is not mounted yet has no folder to open.
                    Some(uri) if !place.removable => Action::Mount(uri.clone()),
                    _ => {
                        let path = place.path.clone();
                        self.navigate(path)
                    }
                }
            }
            Hit::Eject(n) => Action::Eject(self.places[n].path.clone()),
            Hit::Item(i) if ctrl => {
                match self.selected.iter().position(|&s| s == i) {
                    Some(p) => {
                        self.selected.remove(p);
                    }
                    None => self.set_selection([self.selected.clone(), vec![i]].concat()),
                }
                self.anchor = Some(i);
                self.last_click = None;
                Action::Redraw
            }
            Hit::Item(i) if shift => {
                let from = self.anchor.filter(|&a| a < self.items.len()).unwrap_or(i);
                self.set_selection((from.min(i)..=from.max(i)).collect());
                self.last_click = None;
                Action::Redraw
            }
            Hit::Item(i) => {
                let now = Instant::now();
                let double = self
                    .last_click
                    .is_some_and(|(j, t)| j == i && now - t < DOUBLE_CLICK);
                if double {
                    self.last_click = None;
                    return self.open_selected();
                }
                self.last_click = Some((i, now));
                let keep = self.selected.contains(&i) && self.selected.len() > 1;
                if !keep {
                    self.select(Some(i));
                }
                self.press = Some(Press {
                    index: i,
                    at: (x, y),
                    dragging: false,
                    collapse: keep,
                });
                Action::Redraw
            }
            Hit::Empty => {
                if !ctrl && !shift {
                    self.select(None);
                }
                self.last_click = None;
                self.band = Some(((x, y), (x, y)));
                Action::Redraw
            }
            Hit::Nothing => Action::Redraw,
        }
    }

    pub fn motion(&mut self, x: f32, y: f32) -> Action {
        if let Some(grab) = self.sb_drag {
            let before = self.scroll;
            self.scroll_thumb_to(y - grab);
            return redraw_if(self.scroll != before);
        }
        let over = self.on_scrollbar(x, y);
        if over != self.sb_hover {
            self.sb_hover = over;
            return Action::Redraw;
        }
        if let Some((start, _)) = self.band {
            self.band = Some((start, (x, y)));
            let (bx, by, bw, bh) = band_rect(start, (x, y));
            // Only rows touched by the rectangle can intersect it. Allow
            // one extra row for grid labels that reach past the cell edge.
            let (_, top, _, height) = self.cell(0);
            let columns = self.columns();
            let first = (((by - top) / height) as usize).saturating_sub(1) * columns;
            let end = (((by + bh - top) / height) as usize + 1) * columns;
            let inside: Vec<usize> = (first..end.min(self.items.len()))
                .filter(|&i| {
                    let (ix, iy, iw, ih) = self.item_rect(i);
                    ix < bx + bw && bx < ix + iw && iy < by + bh && by < iy + ih
                })
                .collect();
            self.set_selection(inside);
            return Action::Redraw;
        }
        if let Some(press) = &mut self.press {
            if !press.dragging {
                let (dx, dy) = (x - press.at.0, y - press.at.1);
                if dx * dx + dy * dy < DRAG_START * DRAG_START {
                    return Action::Nothing;
                }
                press.dragging = true;
                self.last_click = None;
                return Action::DragStart;
            }
            return Action::DragMove { x, y };
        }
        let hit = match self.hit(x, y) {
            Hit::Empty | Hit::PathField => Hit::Nothing,
            h => h,
        };
        redraw_if(std::mem::replace(&mut self.hover, hit) != hit)
    }

    pub fn release(&mut self, x: f32, y: f32) -> Action {
        if self.sb_drag.take().is_some() {
            return Action::Redraw;
        }
        if self.band.take().is_some() {
            return Action::Redraw;
        }
        let Some(press) = self.press.take() else {
            return Action::Nothing;
        };
        if press.dragging {
            return Action::Drop { x, y };
        }
        if press.collapse {
            self.select(Some(press.index));
            return Action::Redraw;
        }
        Action::Nothing
    }

    pub fn cancel_drag(&mut self) {
        self.press = None;
        self.drop_target = None;
        self.last_click = None;
    }

    /// Значок, который тащат (ведущий), если тащат.
    pub fn dragged(&self) -> Option<usize> {
        self.press.as_ref().filter(|p| p.dragging).map(|p| p.index)
    }

    /// Где схватили значок: точка нажатия относительно угла его клетки.
    pub fn grab(&self) -> Option<(f32, f32)> {
        let p = self.press.as_ref()?;
        let (cx, cy, _, _) = self.cell(p.index);
        Some((p.at.0 - cx, p.at.1 - cy))
    }

    pub fn leave(&mut self) -> Action {
        redraw_if(std::mem::replace(&mut self.hover, Hit::Nothing) != Hit::Nothing)
    }

    // ---- Клавиши ----

    pub fn key(&mut self, k: KeyPress) -> Action {
        let tab_shortcut = k.ctrl
            && (k.key == Key::Tab
                || matches!(k.key, Key::Char(c) if latin(c) == 't' || (k.shift && latin(c) == 'n')));
        if self.input.is_some() && !tab_shortcut {
            return self.input_key(k);
        }
        if k.ctrl {
            if k.key == Key::Tab {
                return self.cycle_tab(k.shift);
            }
            let Key::Char(c) = k.key else {
                return Action::Nothing;
            };
            return match latin(c) {
                '1' => self.change_layout(Layout::Grid),
                '2' => self.change_layout(Layout::List),
                'a' => {
                    self.select_all();
                    Action::Redraw
                }
                'c' if k.shift => self.copy_paths(),
                'c' if !self.selected.is_empty() => Action::Copy(self.selected_paths()),
                'x' if !self.selected.is_empty() => Action::Cut(self.selected_paths()),
                'v' => Action::Paste,
                'n' if k.shift => Action::NewFolder,
                'n' => Action::NewWindow,
                'w' => self.close_tab(),
                't' => self.new_tab(),
                'd' => Action::TogglePin,
                'z' => Action::Undo,
                'r' => Action::Load,
                'h' => {
                    self.show_hidden = !self.show_hidden;
                    Action::ToggleHidden
                }
                'l' => self.start_input(Input::Path),
                'f' => self.start_input(Input::Search),
                _ => Action::Nothing,
            };
        }
        if k.alt {
            return match k.key {
                Key::Left => self.go_back(),
                Key::Right => self.go_forward(),
                Key::Up => self.go_up(),
                Key::Down => self.open_selected(),
                Key::Home => {
                    let home = self.home.clone();
                    self.navigate(home)
                }
                _ => Action::Nothing,
            };
        }
        let current = self.selected.last().copied();
        let cols = self.columns();
        let n = self.items.len();
        let moved = |to: Option<usize>| to.filter(|&t| t < n);
        let target = match k.key {
            Key::Left => moved(current.map_or(Some(0), |c| c.checked_sub(1))),
            Key::Right => moved(current.map_or(Some(0), |c| Some(c + 1))),
            Key::Up => moved(current.map_or(Some(0), |c| c.checked_sub(cols))),
            Key::Down => moved(current.map_or(Some(0), |c| Some(c + cols))),
            Key::Home => moved(Some(0)),
            Key::End => n.checked_sub(1),
            _ => None,
        };
        if let Some(t) = target {
            self.select(Some(t));
            self.ensure_visible(t);
            return Action::Redraw;
        }
        let (_, _, _, page) = self.content();
        match k.key {
            Key::Char(' ') if !k.logo => self.toggle_preview(),
            Key::Escape if self.nav.show => self.toggle_preview(),
            Key::PageUp => redraw_if(self.scroll_by(-page)),
            Key::PageDown => redraw_if(self.scroll_by(page)),
            Key::Return => self.open_selected(),
            Key::BackSpace => self.go_back(),
            Key::F(5) => Action::Load,
            Key::F2 => match self.selected[..] {
                [i] => match self.items.get(i) {
                    Some(item) => Action::Rename(item.path.clone()),
                    None => Action::Nothing,
                },
                [] => Action::Nothing,
                _ => Action::BatchRename,
            },
            Key::Delete if !self.selected.is_empty() => Action::Trash(self.selected_paths()),
            Key::Escape if !self.search.is_empty() => {
                self.search.clear();
                self.apply_search();
                Action::Redraw
            }
            Key::Escape => {
                self.select(None);
                Action::Redraw
            }
            // Буквы — к файлу с таким началом имени, набор подряд продолжает
            // слово (как в Thunar и Finder).
            Key::Char(c) if !k.logo && !c.is_control() => {
                let again = self.typed_at.elapsed() > TYPE_AGAIN;
                if again {
                    self.typed.clear();
                }
                self.typed.push(c);
                self.typed_at = Instant::now();
                let start = match (again, current) {
                    (true, Some(c)) => c + 1,
                    (false, Some(c)) => c,
                    (_, None) => 0,
                };
                let prefix = self.typed.to_lowercase();
                let found = (0..n)
                    .map(|k| (start + k) % n)
                    .find(|&i| self.items[i].name.to_lowercase().starts_with(&prefix));
                match found {
                    Some(i) => {
                        self.select(Some(i));
                        self.ensure_visible(i);
                        Action::Redraw
                    }
                    None => Action::Nothing,
                }
            }
            _ => Action::Nothing,
        }
    }

    // ---- Рисование ----

    fn free_text(&self) -> Option<String> {
        self.free.map(|f| {
            format!(
                "{}: {}",
                mimshel_core::i18n::t(self.language, "status.free"),
                human_size(self.language, f)
            )
        })
    }

    /// The contents of the folder or the current selection.
    fn status(&self) -> String {
        if let Some(error) = self.read_error {
            let key = if self.items.all.is_empty() {
                "folder.retry_read"
            } else {
                "folder.partial_read"
            };
            return mimshel_core::i18n::t(self.language, key).replace(
                "{error}",
                mimshel_core::i18n::t(self.language, Self::path_error(error)),
            );
        }
        if !self.pending_renames.is_empty() {
            return mimshel_core::i18n::t(self.language, "folder.renaming").into();
        }
        let items: Vec<&Item> = self
            .selected
            .iter()
            .filter_map(|&i| self.items.get(i))
            .collect();
        match &items[..] {
            [] => {
                let folders = self.items.iter().filter(|i| i.kind == Kind::Folder).count();
                let files = self.items.len() - folders;
                let size: u64 = self
                    .items
                    .iter()
                    .filter(|i| i.kind != Kind::Folder)
                    .map(|i| i.size)
                    .sum();
                let mut parts = Vec::new();
                if folders > 0 {
                    parts.push(format!(
                        "{folders} {}",
                        count_word(self.language, folders, "folder")
                    ));
                }
                if files > 0 || folders == 0 {
                    let n = files;
                    parts.push(format!(
                        "{n} {}: {}",
                        count_word(self.language, n, "file"),
                        size_with_bytes(self.language, size)
                    ));
                }
                parts.join("  |  ")
            }
            [one] if one.kind == Kind::Folder => {
                let noun = match self.language.resolve() {
                    mimshel_core::i18n::Language::En => "folder",
                    mimshel_core::i18n::Language::Zh => "文件夹",
                    mimshel_core::i18n::Language::ZhTw => "資料夾",
                    _ => "папка",
                };
                format!("«{}»  |  {}", one.name, noun)
            }
            [one] => format!(
                "«{}»  |  {}",
                one.name,
                size_with_bytes(self.language, one.size)
            ),
            many => {
                let size: u64 = many.iter().map(|i| i.size).sum();
                let n = many.len();
                match self.language.resolve() {
                    mimshel_core::i18n::Language::En => format!(
                        "Selected: {n} {}: {}",
                        if n == 1 { "item" } else { "items" },
                        size_with_bytes(self.language, size)
                    ),
                    mimshel_core::i18n::Language::Zh => {
                        format!("已选: {n} 个项目: {}", size_with_bytes(self.language, size))
                    }
                    mimshel_core::i18n::Language::ZhTw => {
                        format!(
                            "已選取：{n} 個項目：{}",
                            size_with_bytes(self.language, size)
                        )
                    }
                    _ => format!(
                        "Выделено: {n} {}: {}",
                        plural(n, ["объект", "объекта", "объектов"]),
                        size_with_bytes(self.language, size)
                    ),
                }
            }
        }
    }

    /// Окно целиком.
    pub fn render(&self, fonts: &mut Fonts, icons: &mut Icons) -> Canvas {
        let (w, h) = (self.size.0.max(1.0) as u32, self.size.1.max(1.0) as u32);
        let mut pm = Canvas::new(w, h).expect("размер не нулевой");
        let (wf, hf) = self.size;
        fill(&mut pm, (0.0, 0.0, wf, hf), theme().bg());
        self.draw_items(&mut pm, fonts, icons);
        if let Some((a, b)) = self.band {
            let (x, y, bw, bh) = band_rect(a, b);
            fill(&mut pm, (x, y, bw, bh), theme().selection());
            stroke(&mut pm, (x, y, bw, bh), theme().accent);
        }
        self.draw_scrollbar(&mut pm);
        if self.layout == Layout::List {
            self.draw_list_header(&mut pm, fonts);
        }
        self.draw_tabs(&mut pm, fonts);
        self.draw_preview(&mut pm, fonts);
        self.draw_sidebar(&mut pm, fonts, icons);
        self.draw_toolbar(&mut pm, fonts, icons);
        // Строка состояния.
        let (cx, _, cw, _) = self.content();
        fill(&mut pm, (cx, hf - STATUS_H, cw, STATUS_H), theme().bg());
        fill(&mut pm, (cx, hf - STATUS_H, cw, 1.0), theme().line());
        let y = hf - STATUS_H + (STATUS_H - status_style().line_height()) / 2.0;
        if let AddressState::Error(key) = self.address_state {
            let style = Style {
                color: theme().error(),
                ..status_style()
            };
            fonts.draw(
                &mut pm,
                mimshel_core::i18n::t(self.language, key),
                &style,
                cx + PAD,
                y,
                Some(cw - 2.0 * PAD),
            );
            return pm;
        }
        let mut room = cw - 2.0 * PAD;
        if let Some(free) = self.free_text() {
            let width = fonts.measure(&free, &status_style());
            fonts.draw(
                &mut pm,
                &free,
                &status_style(),
                cx + cw - PAD - width,
                y,
                None,
            );
            room -= width + 16.0;
        }
        fonts.draw(
            &mut pm,
            &self.status(),
            &status_style(),
            cx + PAD,
            y,
            Some(room.max(1.0)),
        );
        pm
    }

    fn draw_items(&self, pm: &mut Canvas, fonts: &mut Fonts, icons: &mut Icons) {
        let (cx, cy, cw, ch) = self.content();
        if self.loaded && self.items.is_empty() {
            let text = if let Some(error) = self.read_error {
                mimshel_core::i18n::t(self.language, Self::path_error(error))
            } else if self.search.is_empty() {
                match self.language.resolve() {
                    mimshel_core::i18n::Language::En => "Folder is empty",
                    mimshel_core::i18n::Language::Zh => "文件夹为空",
                    mimshel_core::i18n::Language::ZhTw => "資料夾是空的",
                    _ => "Папка пуста",
                }
            } else {
                match self.language.resolve() {
                    mimshel_core::i18n::Language::En => "Nothing found",
                    mimshel_core::i18n::Language::Zh => "未找到",
                    mimshel_core::i18n::Language::ZhTw => "找不到任何項目",
                    _ => "Ничего не найдено",
                }
            };
            let middle = cy + ch / 2.0;
            let name = if self.search.is_empty() {
                "folder-symbolic"
            } else {
                "system-search-symbolic"
            };
            let mut label_y = middle - empty_style().line_height() / 2.0;
            if let Some(img) = icons.get(name, 28) {
                draw_pixmap(
                    pm,
                    &tint(img, [144, 157, 177, 255]),
                    cx + (cw - 28.0) / 2.0,
                    middle - 27.0,
                    28.0,
                );
                label_y = middle + 9.0;
            }
            let tw = fonts.measure(text, &empty_style());
            fonts.draw(
                pm,
                text,
                &empty_style(),
                (cx + (cw - tw) / 2.0).round(),
                label_y,
                None,
            );
            return;
        }
        // Только видимые строки: в большой папке — тысячи файлов.
        let cols = self.columns();
        let first_row = ((self.scroll - PAD) / self.cell_h()).floor().max(0.0) as usize;
        let rows = (ch / self.cell_h()).ceil() as usize + 2;
        let from = first_row * cols;
        let to = ((first_row + rows) * cols).min(self.items.len());
        for i in from..to {
            self.draw_item(pm, fonts, icons, i, (0.0, 0.0));
        }
    }

    /// Значок `i` на холсте, левый верхний угол которого — в точке `origin`
    /// окна (для картинки перетаскивания — угол клетки).
    pub fn draw_item(
        &self,
        pm: &mut Canvas,
        fonts: &mut Fonts,
        icons: &mut Icons,
        i: usize,
        origin: (f32, f32),
    ) {
        let Some(item) = self.items.get(i) else {
            return;
        };
        let (x, y, cw, _) = self.cell(i);
        let (x, y) = (x - origin.0, y - origin.1);
        let selected = self.selected.binary_search(&i).is_ok() || self.drop_target == Some(i);
        let renaming = self.renaming.as_ref() == Some(&item.path);
        if self.layout == Layout::List {
            let row = (x, y + 1.0, cw, theme().density(34.0, 28.0) - 2.0);
            if selected || self.hover == Hit::Item(i) {
                fill_rounded(
                    pm,
                    row,
                    6.0,
                    if selected {
                        theme().selected()
                    } else {
                        theme().hover()
                    },
                );
            } else if i % 2 == 1 {
                fill_rounded(pm, row, 6.0, [255, 255, 255, 6]);
            }
            for name in &item.icons {
                if let Some(img) = icons.get(name, LIST_ICON) {
                    draw_pixmap(
                        pm,
                        img,
                        x + 8.0,
                        y + (theme().density(34.0, 28.0) - LIST_ICON as f32) / 2.0,
                        LIST_ICON as f32,
                    );
                    break;
                }
            }
            if !renaming {
                fonts.draw(
                    pm,
                    &item.name,
                    &label_style(),
                    x + LIST_NAME_X,
                    y + (theme().density(34.0, 28.0) - label_style().line_height()) / 2.0,
                    Some((cw - LIST_NAME_X - SIZE_COLUMN - self.date_width()).max(1.0)),
                );
            }
            let size = if item.kind == Kind::Folder {
                "—".into()
            } else {
                human_size(self.language, item.size)
            };
            if self.date_width() > 0.0
                && let Some(id) = item.id
            {
                let time = id.modified.0;
                let (year, month, day) =
                    mimshel_core::crash::civil_from_days(time.div_euclid(86400));
                let minutes = time.rem_euclid(86400) / 60;
                let value = format!(
                    "{year:04}-{month:02}-{day:02}  {:02}:{:02}",
                    minutes / 60,
                    minutes % 60
                );
                fonts.draw(
                    pm,
                    &value,
                    &status_style(),
                    x + cw - SIZE_COLUMN - DATE_COLUMN + 8.0,
                    y + (self.cell_h() - status_style().line_height()) / 2.0,
                    Some(DATE_COLUMN - 12.0),
                );
            }
            let left = x + cw - 12.0 - fonts.measure(&size, &status_style());
            fonts.draw(
                pm,
                &size,
                &status_style(),
                left,
                y + (theme().density(34.0, 28.0) - status_style().line_height()) / 2.0,
                None,
            );
            return;
        }
        let width = cw - 12.0;
        let lines = if renaming {
            Vec::new()
        } else {
            label_lines(fonts, &item.name, &label_style(), width)
        };
        let lh = label_style().line_height();
        // Выделен — синяя подложка под значком и подписью, как в Thunar;
        // под указателем — светлая.
        let box_h = LABEL_TOP - ICON_TOP + 8.0 + lines.len().max(1) as f32 * lh;
        let back = (x + 4.0, y + ICON_TOP - 4.0, cw - 8.0, box_h);
        if selected {
            fill_rounded(pm, back, 6.0, theme().selected());
        } else if self.hover == Hit::Item(i) {
            fill_rounded(pm, back, 6.0, theme().hover());
        }
        let ix = x + (cw - ICON as f32) / 2.0;
        // Картинки уже лежат в Icons — рисуем по ссылке, не копируя
        // Pixmap для каждого видимого значка.
        for name in &item.icons {
            if let Some(img) = icons.get(name, ICON) {
                draw_pixmap(pm, img, ix, y + ICON_TOP, ICON as f32);
                break;
            }
        }
        for (n, line) in lines.iter().enumerate() {
            let tw = fonts.measure(line, &label_style()).min(width);
            let tx = (x + (cw - tw) / 2.0).round();
            let ty = y + LABEL_TOP + n as f32 * lh;
            fonts.draw(pm, line, &label_style(), tx, ty, Some(width));
        }
    }

    /// Картинка значка, который тащат (полупрозрачная).
    pub fn drag_image(&self, fonts: &mut Fonts, icons: &mut Icons) -> Option<Canvas> {
        let i = self.dragged()?;
        let (cx, cy, cw, ch) = self.cell(i);
        let mut pm = Canvas::new(cw as u32, ch as u32)?;
        self.draw_item(&mut pm, fonts, icons, i, (cx, cy));
        for px in pm.pixmap_mut().data_mut() {
            *px = (u16::from(*px) * 3 / 4) as u8;
        }
        Some(pm)
    }

    /// The scrollbar thumb: `(right edge x, top, height)`; `None` when the
    /// folder fits.
    fn thumb(&self) -> Option<(f32, f32, f32)> {
        let max = self.max_scroll();
        if max <= 0.0 {
            return None;
        }
        let (cx, cy, cw, ch) = self.content();
        let bar_h = (ch * ch / (ch + max)).max(24.0);
        let y = cy + 2.0 + (ch - 4.0 - bar_h) * (self.scroll / max);
        Some((cx + cw - 3.0, y, bar_h))
    }

    /// Over the scrollbar's strip at the right of the files.
    fn on_scrollbar(&self, x: f32, y: f32) -> bool {
        let (cx, cy, cw, ch) = self.content();
        self.thumb().is_some() && x >= cx + cw - SB_HIT && x < cx + cw && y >= cy && y < cy + ch
    }

    /// Scroll so that the thumb's top is at `top` (dragging it).
    fn scroll_thumb_to(&mut self, top: f32) {
        let Some((_, _, bar_h)) = self.thumb() else {
            return;
        };
        let (_, cy, _, ch) = self.content();
        let track = (ch - 4.0 - bar_h).max(1.0);
        let k = ((top - cy - 2.0) / track).clamp(0.0, 1.0);
        self.scroll = k * self.max_scroll();
    }

    fn draw_scrollbar(&self, pm: &mut Canvas) {
        let Some((right, y, bar_h)) = self.thumb() else {
            return;
        };
        let active = self.sb_hover || self.sb_drag.is_some();
        let (w, color) = if active {
            (SB_WIDE, theme().muted())
        } else {
            (SB_THIN, theme().off())
        };
        fill_rounded(pm, (right - w, y, w, bar_h), w / 2.0, color);
    }

    fn date_width(&self) -> f32 {
        if self.content().2 >= 490.0 {
            DATE_COLUMN
        } else {
            0.0
        }
    }

    fn draw_list_header(&self, pm: &mut Canvas, fonts: &mut Fonts) {
        use mimshel_core::i18n::t;
        let (x, bottom, w, _) = self.content();
        fill(pm, (x, self.files_top(), w, LIST_HEADER_H), theme().bg());
        fill(
            pm,
            (x + PAD, bottom - 1.0, w - 2.0 * PAD, 1.0),
            theme().line(),
        );
        let y = self.files_top() + (LIST_HEADER_H - heading_style().line_height()) / 2.0;
        let label = |column, key| {
            let suffix = if column != self.sort.by {
                ""
            } else if self.sort.descending {
                " ▼"
            } else {
                " ▲"
            };
            format!("{}{suffix}", t(self.language, key))
        };
        let right = x + w - PAD;
        fonts.draw(
            pm,
            &label(Column::Name, "folder.name"),
            &heading_style(),
            x + PAD + LIST_NAME_X,
            y,
            Some((w - 2.0 * PAD - LIST_NAME_X - SIZE_COLUMN - self.date_width()).max(1.0)),
        );
        if self.date_width() > 0.0 {
            fonts.draw(
                pm,
                &label(Column::Modified, "folder.modified"),
                &heading_style(),
                right - SIZE_COLUMN - DATE_COLUMN + 8.0,
                y,
                Some(DATE_COLUMN - 12.0),
            );
        }
        let size = label(Column::Size, "folder.size");
        let left = right - 12.0 - fonts.measure(&size, &heading_style());
        fonts.draw(pm, &size, &heading_style(), left, y, None);
    }

    fn current_place(&self) -> Option<usize> {
        self.places
            .iter()
            .enumerate()
            .filter(|(_, place)| place.path.is_absolute() && self.dir.starts_with(&place.path))
            .max_by_key(|(_, place)| place.path.as_os_str().len())
            .map(|(index, _)| index)
    }

    fn draw_sidebar(&self, pm: &mut Canvas, fonts: &mut Fonts, icons: &mut Icons) {
        let (_, hf) = self.size;
        fill(
            pm,
            (0.0, TOOLBAR_H, SIDEBAR_W, hf - TOOLBAR_H),
            theme().panel(),
        );
        fill(
            pm,
            (SIDEBAR_W - 1.0, TOOLBAR_H, 1.0, hf - TOOLBAR_H),
            theme().line(),
        );
        let current = self.current_place();
        for (y, row) in self.side_rows() {
            match row {
                SideRow::Heading(section) => fonts.draw(
                    pm,
                    section.title_lang(self.language),
                    &heading_style(),
                    15.0,
                    y + (HEADING_H - heading_style().line_height()) / 2.0 + 2.0,
                    None,
                ),
                SideRow::Place(n) => {
                    let place = &self.places[n];
                    let row = (
                        7.0,
                        y + 1.0,
                        SIDEBAR_W - 15.0,
                        theme().density(30.0, 26.0) - 2.0,
                    );
                    if current == Some(n) {
                        fill_rounded(pm, row, 7.0, theme().selected());
                    } else if matches!(self.hover, Hit::Place(h) | Hit::Eject(h) if h == n) {
                        fill_rounded(pm, row, 7.0, theme().hover());
                    }
                    let s = SIDE_ICON as f32;
                    if let Some(img) = icons.get(place.icon, SIDE_ICON) {
                        let color = if current == Some(n) {
                            theme().link()
                        } else {
                            theme().text()
                        };
                        draw_pixmap(
                            pm,
                            &tint(img, color),
                            16.0,
                            y + (theme().density(30.0, 26.0) - s) / 2.0,
                            s,
                        );
                    }
                    let right = if place.removable { 34.0 } else { 8.0 };
                    fonts.draw(
                        pm,
                        &place.name,
                        &side_style(),
                        42.0,
                        y + (theme().density(30.0, 26.0) - side_style().line_height()) / 2.0,
                        Some(SIDEBAR_W - 42.0 - right),
                    );
                    if place.removable
                        && let Some(img) = icons.get("media-eject-symbolic", SIDE_ICON)
                    {
                        let ex = SIDEBAR_W - 26.0;
                        draw_pixmap(
                            pm,
                            &tint(img, theme().text()),
                            ex,
                            y + (theme().density(30.0, 26.0) - s) / 2.0,
                            s,
                        );
                    }
                }
            }
        }
    }

    fn draw_layout_switch(&self, pm: &mut Canvas) {
        let (gx, gy, _, gh) = self.layout_rect(Layout::Grid);
        fill_rounded(
            pm,
            (gx - 2.0, gy - 2.0, BUTTON * 2.0 + 4.0, gh + 4.0),
            8.0,
            theme().bg(),
        );
        for layout in [Layout::Grid, Layout::List] {
            let rect = self.layout_rect(layout);
            let active = layout == self.layout;
            if active || self.hover == Hit::Layout(layout) {
                fill_rounded(
                    pm,
                    rect,
                    6.0,
                    if active {
                        theme().selected()
                    } else {
                        theme().hover()
                    },
                );
            }
            let (x, y, w, h) = rect;
            let (x, y) = (x + w / 2.0 - 6.0, y + h / 2.0 - 6.0);
            let color = if active {
                theme().link()
            } else {
                theme().text()
            };
            match layout {
                Layout::Grid => {
                    for dx in [0.0, 7.0] {
                        for dy in [0.0, 7.0] {
                            fill_rounded(pm, (x + dx, y + dy, 5.0, 5.0), 1.0, color);
                        }
                    }
                }
                Layout::List => {
                    for dy in [0.0, 5.0, 10.0] {
                        fill(pm, (x, y + dy, 2.0, 2.0), color);
                        fill(pm, (x + 4.0, y + dy, 9.0, 2.0), color);
                    }
                }
            }
        }
    }

    fn draw_toolbar(&self, pm: &mut Canvas, fonts: &mut Fonts, icons: &mut Icons) {
        let (wf, _) = self.size;
        fill(pm, (0.0, 0.0, wf, TOOLBAR_H), theme().toolbar());
        fill(pm, (0.0, TOOLBAR_H - 1.0, wf, 1.0), theme().line());
        let buttons = [
            (Hit::Back, "go-previous-symbolic", !self.back.is_empty()),
            (Hit::Forward, "go-next-symbolic", !self.forward.is_empty()),
            (Hit::Up, "go-up-symbolic", self.dir.parent().is_some()),
            (Hit::Home, "go-home-symbolic", true),
        ];
        for (n, (hit, icon, enabled)) in buttons.into_iter().enumerate() {
            self.draw_button(pm, icons, Self::button_rect(n), hit, icon, enabled);
        }
        self.draw_layout_switch(pm);
        self.draw_tools(pm, fonts);
        let search_on = !self.search.is_empty() || self.input.is_some_and_search();
        if search_on {
            let (x, y, w, h) = self.search_rect();
            fill_rounded(pm, (x, y, w, h), 6.0, theme().selected());
        }
        self.draw_button(
            pm,
            icons,
            self.search_rect(),
            Hit::Search,
            "system-search-symbolic",
            true,
        );
        // Строка пути (или поиска).
        let (fx, fy, fw, fh) = self.field_rect();
        fill_rounded(pm, (fx, fy, fw, fh), 6.0, theme().bg());
        if matches!(self.address_state, AddressState::Error(_)) {
            fill(
                pm,
                (fx + 5.0, fy + fh - 2.0, fw - 10.0, 2.0),
                theme().error(),
            );
        }
        let searching = self
            .input
            .as_ref()
            .is_some_and(|(k, _)| *k == Input::Search)
            || (self.input.is_none() && !self.search.is_empty());
        let icon = if searching {
            "system-search-symbolic"
        } else if self.dir == self.home {
            "user-home-symbolic"
        } else {
            "folder-symbolic"
        };
        let s = SIDE_ICON as f32;
        if let Some(img) = icons.get(icon, SIDE_ICON) {
            draw_pixmap(
                pm,
                &tint(img, theme().text()),
                fx + 8.0,
                fy + (fh - s) / 2.0,
                s,
            );
        }
        let tx = fx + 30.0;
        let ty = fy + (fh - path_style().line_height()) / 2.0;
        let room = fw - 38.0;
        match &self.input {
            Some((_, field)) => draw_field(pm, fonts, field, tx, ty, room),
            None if searching => {
                fonts.draw(pm, &self.search, &path_style(), tx, ty, Some(room));
            }
            None => self.draw_crumbs(pm, fonts, tx, ty, room),
        }
        if self.input.is_some()
            && self
                .input
                .as_ref()
                .is_some_and(|(k, f)| *k == Input::Search && f.is_empty())
        {
            fonts.draw(
                pm,
                mimshel_core::i18n::t(self.language, "folder.search_placeholder"),
                &placeholder_style(),
                tx + 2.0,
                ty,
                Some(room),
            );
        }
    }

    fn draw_button(
        &self,
        pm: &mut Canvas,
        icons: &mut Icons,
        (x, y, w, h): Rect,
        hit: Hit,
        icon: &str,
        enabled: bool,
    ) {
        if enabled && self.hover == hit {
            fill_rounded(pm, (x, y, w, h), 6.0, theme().hover());
        }
        if let Some(img) = icons.get(icon, SIDE_ICON) {
            let img = tint(
                img,
                if enabled {
                    theme().text()
                } else {
                    theme().off()
                },
            );
            let s = SIDE_ICON as f32;
            draw_pixmap(pm, &img, x + (w - s) / 2.0, y + (h - s) / 2.0, s);
        }
    }
}

/// Идёт ли ввод поиска.
trait SearchInput {
    fn is_some_and_search(&self) -> bool;
}

impl SearchInput for Option<(Input, TextField)> {
    fn is_some_and_search(&self) -> bool {
        self.as_ref().is_some_and(|(k, _)| *k == Input::Search)
    }
}

/// Поле ввода: текст, выделение и курсор. Длинный текст — виден конец у
/// курсора.
fn draw_field(pm: &mut Canvas, fonts: &mut Fonts, field: &TextField, x: f32, y: f32, room: f32) {
    let cursor_x = fonts.measure(field.before_cursor(), &path_style());
    let shift = (cursor_x - room + 2.0).max(0.0);
    let Some(mut line) = Canvas::with_scale(
        room.ceil() as u32,
        path_style().line_height().ceil() as u32,
        pm.scale(),
    ) else {
        return;
    };
    let selection = field.selection();
    if !selection.is_empty() {
        let start = fonts.measure(field.before_selection(), &path_style());
        let sw = fonts.measure(selection, &path_style());
        fill(
            &mut line,
            (start - shift, 0.0, sw, path_style().line_height()),
            theme().selection(),
        );
    }
    fonts.draw(&mut line, field.text(), &path_style(), -shift, 0.0, None);
    if selection.is_empty() {
        fill(
            &mut line,
            (cursor_x - shift, 1.0, 1.2, path_style().line_height() - 2.0),
            theme().text(),
        );
    }
    pm.draw_canvas(x, y, &line, &PixmapPaint::default());
}

fn redraw_if(changed: bool) -> Action {
    if changed {
        Action::Redraw
    } else {
        Action::Nothing
    }
}

/// Count noun for a folder/file count in `lang`.
/// en: 1 folder / N folders; zh: N 个文件夹 (no plural); ru: upstream plural().
fn count_word(lang: mimshel_core::i18n::Language, n: usize, kind: &str) -> String {
    let lang = lang.resolve();
    match (lang, kind) {
        (mimshel_core::i18n::Language::En, "folder") => {
            if n == 1 {
                "folder".into()
            } else {
                "folders".into()
            }
        }
        (mimshel_core::i18n::Language::En, _) => {
            if n == 1 {
                "file".into()
            } else {
                "files".into()
            }
        }
        (mimshel_core::i18n::Language::Zh, "folder") => "个文件夹".into(),
        (mimshel_core::i18n::Language::Zh, _) => "个文件".into(),
        (mimshel_core::i18n::Language::ZhTw, "folder") => "個資料夾".into(),
        (mimshel_core::i18n::Language::ZhTw, _) => "個檔案".into(),
        _ => plural(
            n,
            if kind == "folder" {
                ["папка", "папки", "папок"]
            } else {
                ["файл", "файла", "файлов"]
            },
        )
        .to_string(),
    }
}

/// Слово по числу: 1 папка, 3 папки, 5 папок.
fn plural(n: usize, [one, few, many]: [&'static str; 3]) -> &'static str {
    match (n % 10, n % 100) {
        (1, r) if r != 11 => one,
        (2..=4, r) if !(12..=14).contains(&r) => few,
        _ => many,
    }
}

/// Размер словами, как у Thunar: «73,1 КиБ».
fn human_size(lang: mimshel_core::i18n::Language, bytes: u64) -> String {
    let lang = lang.resolve();
    if bytes < 1024 {
        let word = match lang {
            mimshel_core::i18n::Language::En => {
                if bytes == 1 {
                    "byte"
                } else {
                    "bytes"
                }
            }
            mimshel_core::i18n::Language::Zh => "字节",
            mimshel_core::i18n::Language::ZhTw => "位元組",
            _ => plural(bytes as usize, ["байт", "байта", "байт"]),
        };
        return format!("{bytes} {word}");
    }
    let units = match lang {
        mimshel_core::i18n::Language::Ru => ["КиБ", "МиБ", "ГиБ", "ТиБ"],
        _ => ["KiB", "MiB", "GiB", "TiB"],
    };
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < units.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let text = format!("{value:.1} {}", units[unit]);
    match lang {
        mimshel_core::i18n::Language::Ru => text.replace('.', ","),
        _ => text,
    }
}

/// «73,1 КиБ (74 846 байт)»; меньше килобайта — просто байты.
fn size_with_bytes(lang: mimshel_core::i18n::Language, bytes: u64) -> String {
    if bytes < 1024 {
        return human_size(lang, bytes);
    }
    let lang = lang.resolve();
    let sep = match lang {
        mimshel_core::i18n::Language::Ru => '\u{a0}',
        _ => ',',
    };
    let word = match lang {
        mimshel_core::i18n::Language::En => "bytes",
        mimshel_core::i18n::Language::Zh => "字节",
        mimshel_core::i18n::Language::ZhTw => "位元組",
        _ => "байт",
    };
    let digits = bytes.to_string();
    let mut grouped = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(sep);
        }
        grouped.push(c);
    }
    format!("{} ({grouped} {word})", human_size(lang, bytes))
}

/// Прямоугольник рамки между точкой начала и указателем.
fn band_rect(a: (f32, f32), b: (f32, f32)) -> Rect {
    (
        a.0.min(b.0),
        a.1.min(b.1),
        (a.0 - b.0).abs(),
        (a.1 - b.1).abs(),
    )
}

fn fill(pm: &mut Canvas, (x, y, w, h): Rect, color: [u8; 4]) {
    if let Some(r) = tiny_skia::Rect::from_xywh(x, y, w, h) {
        pm.fill_rect(r, &paint(color), Transform::identity(), None);
    }
}

fn fill_rounded(pm: &mut Canvas, (x, y, w, h): Rect, r: f32, color: [u8; 4]) {
    if let Some(path) = rounded(x, y, w, h, r) {
        pm.fill_path(
            &path,
            &paint(color),
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

fn stroke(pm: &mut Canvas, (x, y, w, h): Rect, color: [u8; 4]) {
    let Some(r) =
        tiny_skia::Rect::from_xywh(x + 0.5, y + 0.5, (w - 1.0).max(0.5), (h - 1.0).max(0.5))
    else {
        return;
    };
    let path = tiny_skia::PathBuilder::from_rect(r);
    let s = tiny_skia::Stroke {
        width: 1.0,
        ..tiny_skia::Stroke::default()
    };
    pm.stroke_path(&path, &paint(color), &s, Transform::identity(), None);
}

/// Картинку (в пикселях экрана) — квадратом `size` точек в точке `x`, `y`.
fn draw_pixmap(pm: &mut Canvas, img: &Pixmap, x: f32, y: f32, size: f32) {
    let k = size / img.width().max(1) as f32;
    let t = Transform::from_scale(k, k).post_translate(x, y);
    let quality = PixmapPaint {
        quality: FilterQuality::Bicubic,
        ..PixmapPaint::default()
    };
    pm.draw_pixmap(0, 0, img.as_ref(), &quality, t, None);
}

/// Одноцветный значок — в нужный цвет (форма — по прозрачности).
fn tint(img: &Pixmap, [r, g, b, a]: [u8; 4]) -> Pixmap {
    let mut out = img.clone();
    for px in out.pixels_mut() {
        let alpha = (u16::from(px.alpha()) * u16::from(a) / 255) as u8;
        let mul = |c: u8| (u16::from(c) * u16::from(alpha) / 255) as u8;
        if let Some(c) = tiny_skia::PremultipliedColorU8::from_rgba(mul(r), mul(g), mul(b), alpha) {
            *px = c;
        }
    }
    out
}

/// Загрузить значки окна заранее (места, кнопки, частые типы файлов).
pub fn preload(icons: &mut Icons, places: &[Place]) {
    for place in places {
        icons.get(place.icon, SIDE_ICON);
    }
    for name in [
        "go-previous-symbolic",
        "go-next-symbolic",
        "go-up-symbolic",
        "go-home-symbolic",
        "system-search-symbolic",
        "user-home-symbolic",
        "folder-symbolic",
        "media-eject-symbolic",
    ] {
        icons.get(name, SIDE_ICON);
    }
    for name in [
        "folder",
        "folder-documents",
        "folder-download",
        "folder-pictures",
        "folder-music",
        "folder-videos",
        "folder-desktop",
        "text-x-generic",
        "image-x-generic",
        "image-png",
        "image-jpeg",
        "application-pdf",
        "application-x-executable",
        "audio-x-generic",
        "video-x-generic",
        "package-x-generic",
        "unknown",
    ] {
        icons.get(name, ICON);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, kind: Kind) -> Item {
        Item {
            id: None,
            path: PathBuf::from(format!("/дом/{name}")),
            name: name.into(),
            kind,
            icons: vec![],
            size: 1000,
        }
    }

    #[test]
    fn search_reuses_items_and_resets_keys_after_refresh() {
        let mut v = view(0);
        v.set_items(vec![
            item("Январь", Kind::File),
            item("Февраль", Kind::File),
        ]);
        let original = v.items[0].name.as_ptr();
        v.select_all();
        v.search = "ян".into();
        v.apply_search();
        assert_eq!(v.items[0].name.as_ptr(), original);
        assert_eq!(v.selected, [0]);
        assert_eq!(v.items()[0].name, "Январь");
        v.set_items(vec![
            item("Декабрь", Kind::File),
            item("Январь", Kind::File),
        ]);
        assert_eq!(v.items()[0].name, "Январь");
        v.search.clear();
        v.apply_search();
        assert_eq!(v.selected, [1]);
    }

    #[test]
    fn tab_strip_consumes_middle_button_and_wheel_only_in_its_bounds() {
        let mut v = view(3);
        v.new_tab();
        v.navigate("/дом/B".into());
        let (x, y) = (SIDEBAR_W + 30.0, TOOLBAR_H + 12.0);
        assert_eq!(v.press(x, y, 4, false, false), Action::Load);
        assert_eq!(v.dir(), Path::new("/дом"));
        assert_eq!(v.press(x, y, 5, false, false), Action::Load);
        assert_eq!(v.dir(), Path::new("/дом/B"));
        v.set_items(view(200).items.all);
        assert_eq!(v.press(x, 190.0, 5, false, false), Action::Redraw);
        assert!(v.scroll > 0.0);
        assert_eq!(v.dir(), Path::new("/дом/B"));
        assert_eq!(v.press(x, y, 2, false, false), Action::Redraw);
        assert_eq!(v.dir(), Path::new("/дом/B"));
        assert_eq!(v.close_tab(), Action::Close);
    }

    #[test]
    fn search_editor_allows_new_folder_and_reveals_it_in_either_message_order() {
        for already_visible in [false, true] {
            let mut v = view(6);
            let mut all = v.items().to_vec();
            v.key(KeyPress {
                ctrl: true,
                ..KeyPress::plain(Key::Char('f'))
            });
            v.key(KeyPress::plain(Key::Char('3')));
            assert_eq!(
                v.key(KeyPress {
                    ctrl: true,
                    shift: true,
                    ..KeyPress::plain(Key::Char('n'))
                }),
                Action::NewFolder
            );
            let created = item("Новая папка", Kind::Folder);
            all.insert(0, created.clone());
            if already_visible {
                v.set_items(all.clone());
            }
            v.reveal_created(created.path.clone());
            if !already_visible {
                v.set_items(all);
            }
            assert!(v.input.is_none() && v.search.is_empty());
            assert_eq!(v.selected_paths(), [created.path]);
        }
    }

    #[test]
    fn last_row_stays_visible_when_the_tab_strip_appears() {
        let mut v = view(120);
        let all = v.items().to_vec();
        v.change_layout(Layout::List);
        v.key(KeyPress::plain(Key::End));
        let before = v.selected_paths();
        assert_eq!(v.scroll, v.max_scroll());
        v.new_tab();
        v.cycle_tab(false);
        v.set_items(all);
        assert_eq!(v.scroll, v.max_scroll());
        assert_eq!(v.selected_paths(), before);
        let (_, y, _, h) = v.cell(v.items.len() - 1);
        let (_, top, _, height) = v.content();
        assert!(y + h <= top + height);
    }

    #[test]
    fn tab_position_survives_two_switches_before_the_listing_arrives() {
        let mut v = view(150);
        let all = v.items().to_vec();
        v.change_layout(Layout::List);
        v.search = "файл".into();
        v.apply_search();
        v.selected = vec![35, 38, 39];
        v.anchor = Some(38);
        v.scroll = 980.;
        let id = v.tab_id();
        let selected = v.selected_paths();
        v.new_tab();
        let second = v.tab_id();
        assert_ne!(id, second);
        assert!(v.search.is_empty());
        v.set_items(all.clone());
        v.scroll = 402.;
        v.cycle_tab(false);
        v.cycle_tab(true);
        v.cycle_tab(false);
        v.set_items(all.clone());
        assert_eq!(v.tab_id(), id);
        assert_eq!(v.search, "файл");
        assert_eq!(v.anchor, Some(38));
        assert_eq!(v.selected_paths(), selected);
        assert_eq!(v.scroll, 980.);
        v.close_tab();
        v.set_items(all);
        assert_eq!(v.scroll, 402.);
        assert!(v.selected.is_empty() && !v.has_tab(id));
    }

    #[test]
    fn list_header_sorts_both_directions_and_preserves_selection_through_search() {
        let mut v = view(4);
        v.change_layout(Layout::List);
        v.items.all[1].size = 32;
        v.items.all[2].size = 2;
        v.items.all[3].size = 18;
        v.selected = vec![1, 3];
        let keep = v.selected_paths();
        let header = TOOLBAR_H + 10.;
        v.press(835., header, 1, false, false);
        assert_eq!(
            v.items().iter().map(|i| i.size).collect::<Vec<_>>(),
            [1000, 32, 18, 2]
        );
        assert_eq!(v.selected_paths(), keep);
        v.search = "файл".into();
        v.apply_search();
        v.press(835., header, 1, false, false);
        assert_eq!(
            v.items().iter().map(|i| i.size).collect::<Vec<_>>(),
            [2, 18, 32]
        );
        assert_eq!(v.selected_paths(), vec![keep[1].clone(), keep[0].clone()]);
        v.press(300., header, 1, false, false);
        assert_eq!(v.selected_paths(), keep);
        assert!(matches!(
            v.key(KeyPress::plain(Key::F2)),
            Action::BatchRename
        ));
    }

    #[test]
    fn band_matches_full_scan_after_scrolling_in_both_layouts() {
        let mut v = view(500);
        for layout in [Layout::Grid, Layout::List] {
            v.change_layout(layout);
            for scroll in [0., 191.5, v.max_scroll()] {
                v.scroll = scroll;
                for (start, end) in [
                    ((197., 88.), (608., 260.)),
                    ((802., 400.), (201., 111.)),
                    ((380., 84.), (532., 85.)),
                ] {
                    let (bx, by, bw, bh) = band_rect(start, end);
                    let all: Vec<_> = (0..v.items.len())
                        .filter(|&i| {
                            let (x, y, w, h) = v.item_rect(i);
                            x < bx + bw && bx < x + w && y < by + bh && by < y + h
                        })
                        .collect();
                    v.band = Some((start, start));
                    v.motion(end.0, end.1);
                    assert_eq!(all, v.selected);
                }
            }
        }
    }

    #[test]
    fn background_tabs_have_separate_history() {
        let mut v = view(3);
        v.navigate("/дом/A".into());
        v.new_tab();
        assert_eq!(v.go_back(), Action::Nothing);
        v.navigate("/дом/B".into());
        assert_eq!(v.cycle_tab(true), Action::Load);
        assert_eq!(v.dir(), Path::new("/дом/A"));
        assert_eq!(v.go_back(), Action::Load);
        assert_eq!(v.dir(), Path::new("/дом"));
        assert_eq!(v.close_tab(), Action::Load);
        assert_eq!(v.dir(), Path::new("/дом/B"));
        assert_eq!(v.close_tab(), Action::Close);
    }

    #[test]
    fn breadcrumbs_preserve_edit_and_preview_ignores_stale_results() {
        let mut v = view(5);
        v.select(Some(1));
        assert_eq!(v.key(KeyPress::plain(Key::Char(' '))), Action::Redraw);
        let path = v.preview_request().unwrap().to_owned();
        v.select(Some(2));
        assert!(!v.set_preview(path, Preview::Text("old".into())));
        assert!(v.set_preview(v.items[2].path.clone(), Preview::Text("current".into())));
        assert_eq!(v.hit(880.0, 200.0), Hit::Nothing);
        v.navigate("/дом/Главы/Один".into());
        let mut fonts = Fonts::new("Inter");
        let mut icons = Icons::new("hicolor");
        v.render(&mut fonts, &mut icons);
        let x = v.nav.crumbs.borrow().last().unwrap().0 + 6.0;
        assert_eq!(v.press(x, 26.0, 1, false, false), Action::Load);
        assert_eq!(v.dir(), Path::new("/дом/Главы"));
        v.render(&mut fonts, &mut icons);
        v.press(480.0, 26.0, 1, false, false);
        assert!(matches!(v.input, Some((Input::Path, _))));
    }

    fn view(n: usize) -> FolderView {
        let mut v = FolderView::new(PathBuf::from("/дом"), vec![], (900, 560));
        let mut items = vec![item("Папка", Kind::Folder)];
        items.extend((1..n).map(|k| item(&format!("файл{k}.txt"), Kind::File)));
        v.set_items(items);
        v
    }

    /// The reviewer's steps: an anchor on the 3rd file, a search that
    /// leaves two, Shift-click, Ctrl-click, F2 — an index past the end.
    #[test]
    fn a_shorter_list_keeps_selection_and_anchor_in_range() {
        let mut v = view(5);
        let (x, y) = center(&v, 3);
        v.press(x, y, 1, false, false);
        assert_eq!(v.anchor, Some(3));
        // The anchor's file stays in the list: it moves with it.
        v.search = "файл3".into();
        v.apply_search();
        assert_eq!((v.items.len(), v.anchor), (1, Some(0)));
        // The anchor's file is filtered out: no anchor, nothing past the end.
        v.search = "файл1".into();
        v.apply_search();
        assert_eq!(v.anchor, None);
        let (x, y) = center(&v, 0);
        v.press(x, y, 1, false, true);
        assert!(v.selected.iter().all(|&i| i < v.items.len()));
        // A selection number that is stale all the same must not panic.
        v.selected = vec![7];
        assert_eq!(v.key(KeyPress::plain(Key::F2)), Action::Nothing);
    }

    #[test]
    fn pending_click_follows_its_file_or_cancels_when_it_disappears() {
        for names in [vec!["A", "B", "C"], vec!["C", "B"], vec!["B", "D"]] {
            let mut v = view(2);
            v.set_items(vec![item("B", Kind::File), item("C", Kind::File)]);
            v.select_all();
            let (x, y) = center(&v, 1);
            v.press(x, y, 1, false, false);
            v.set_items(names.iter().map(|n| item(n, Kind::File)).collect());
            v.release(x, y);
            let target = if names.contains(&"C") {
                Action::Trash(vec![item("C", Kind::File).path])
            } else {
                Action::Nothing
            };
            assert_eq!(v.key(KeyPress::plain(Key::Delete)), target);
        }
    }

    #[test]
    fn the_scrollbar_can_be_dragged() {
        let mut v = view(200);
        let max = v.max_scroll();
        assert!(max > 0.0, "200 files do not fit");
        let (right, top, bar_h) = v.thumb().expect("a scrollbar");
        let x = right - 2.0;
        // Hovering widens it.
        assert_eq!(v.motion(x, top + 5.0), Action::Redraw);
        // Take the thumb and drag it to the bottom.
        assert_eq!(
            v.press(x, top + bar_h / 2.0, 1, false, false),
            Action::Redraw
        );
        v.motion(x, 10_000.0);
        assert_eq!(v.scroll, max);
        assert_eq!(v.release(x, 10_000.0), Action::Redraw);
        // A press low on the empty track jumps there; up again at the top.
        let (_, cy, _, _) = v.content();
        v.press(x, cy + 1.0, 1, false, false);
        v.release(x, cy + 1.0);
        assert_eq!(v.scroll, 0.0);
        // A folder that fits has no scrollbar to take.
        let mut small = view(3);
        assert!(small.thumb().is_none());
        small.press(x, top + 5.0, 1, false, false);
        assert!(small.sb_drag.is_none());
    }

    /// Середина картинки значка `i`.
    fn center(v: &FolderView, i: usize) -> (f32, f32) {
        let (x, y, w, _) = v.cell(i);
        (x + w / 2.0, y + ICON_TOP + 20.0)
    }

    #[test]
    fn list_switch_keeps_selection_geometry_and_keyboard_navigation() {
        let mut v = view(120);
        v.set_size(MIN_SIZE);
        v.key(KeyPress::plain(Key::End));
        let button = v.layout_rect(Layout::List);
        assert_eq!(
            v.press(button.0 + 8.0, button.1 + 8.0, 1, false, false),
            Action::LayoutChanged(Layout::List)
        );
        assert_eq!(v.selected, [119]);
        let (x, y, w, h) = v.cell(119);
        assert_eq!(v.hit(x + w - 24.0, y + h / 2.0), Hit::Item(119));
        assert_eq!(v.hit(x + 40.0, TOOLBAR_H + 4.0), Hit::Nothing);
        assert!(matches!(v.key(KeyPress::plain(Key::F2)), Action::Rename(_)));
        v.key(KeyPress::plain(Key::Up));
        assert_eq!(v.selected, [118]);
        let ctrl = |c| KeyPress {
            ctrl: true,
            ..KeyPress::plain(Key::Char(c))
        };
        assert_eq!(v.key(ctrl('1')), Action::LayoutChanged(Layout::Grid));
        assert_eq!(v.selected, [118]);
        assert_eq!(v.key(ctrl('2')), Action::LayoutChanged(Layout::List));
        let (x, y, _, h) = v.cell(118);
        assert_eq!(v.hit(x + 40.0, y + h / 2.0), Hit::Item(118));
    }

    #[test]
    fn sidebar_scrolls_without_moving_files_and_tracks_the_nearest_place() {
        let mut v = view(120);
        let mut places: Vec<_> = (0..20)
            .map(|i| Place {
                path: PathBuf::from(format!("/disk{i}")),
                name: format!("Disk {i}"),
                icon: "folder-symbolic",
                section: Section::Devices,
                removable: true,
                remote: None,
            })
            .collect();
        places[1].path = PathBuf::from("/disk0/projects");
        v.dir = PathBuf::from("/disk0/projects/demo");
        v.set_places(places);
        assert_eq!(v.current_place(), Some(1));
        v.set_size(MIN_SIZE);
        for _ in 0..20 {
            v.press(50.0, 150.0, 5, false, false);
        }
        assert_eq!(v.scroll, 0.0);
        let (last_y, _) = *v.side_rows().last().unwrap();
        assert!(last_y + theme().density(30.0, 26.0) <= v.size.1);
        assert_eq!(v.hit(50.0, last_y + 12.0), Hit::Place(19));
        v.set_places(vec![]);
        assert_eq!(v.side_scroll, 0.0);
    }

    #[test]
    fn grid_rows_left_to_right_and_hit() {
        let v = view(20);
        let cols = v.columns();
        assert!(cols >= 5, "в окне 900 точек — не меньше 5 столбцов: {cols}");
        let (x0, y0, _, _) = v.cell(0);
        let (x1, y1, _, _) = v.cell(1);
        assert!(x1 > x0 && y1 == y0, "второй — правее в той же строке");
        assert!(v.cell(cols).1 > y0, "следующая строка ниже");
        let (cx, cy) = center(&v, 3);
        assert_eq!(v.hit(cx, cy), Hit::Item(3));
        assert_eq!(v.hit(x0 + 1.0, y0 + 1.0), Hit::Empty, "угол клетки — пусто");
        assert_eq!(v.hit(20.0, 20.0), Hit::Back);
        assert_eq!(v.hit(400.0, 24.0), Hit::PathField);
        assert_eq!(v.hit(880.0, 24.0), Hit::Search);
        assert_eq!(plural(1, ["папка", "папки", "папок"]), "папка");
        assert_eq!(plural(3, ["папка", "папки", "папок"]), "папки");
        assert_eq!(plural(11, ["папка", "папки", "папок"]), "папок");
        assert_eq!(plural(22, ["файл", "файла", "файлов"]), "файла");
    }

    #[test]
    fn late_rename_does_not_change_another_folder() {
        let mut v = view(4);
        let old = PathBuf::from("/дом/old.txt");
        v.rename_started(old.clone());
        assert!(v.status().contains("Переимен"));
        v.navigate("/дом/Папка".into());
        v.rename_done(&old, Some("/дом/new.txt".into()));
        assert!(v.pending_select.is_none());
        assert!(v.pending_renames.is_empty());
    }

    #[test]
    fn unavailable_and_partial_listing_can_be_retried() {
        let mut v = view(3);
        v.set_listing(Vec::new(), Some(std::io::ErrorKind::PermissionDenied));
        assert!(v.status().contains("Нет доступа"));
        assert_eq!(v.key(KeyPress::plain(Key::F(5))), Action::Load);
        v.set_listing(
            vec![item("name", Kind::File)],
            Some(std::io::ErrorKind::Other),
        );
        assert!(v.status().contains("неполный"));
        assert_eq!(v.items().len(), 1);
        v.set_items(Vec::new());
        assert!(!v.status().contains("F5"));
    }

    #[test]
    fn status_like_thunar() {
        let mut v = view(4);
        v.set_free(Some(45_964_327_731));
        assert_eq!(v.free_text().as_deref(), Some("Свободно: 42,8 ГиБ"));
        assert_eq!(v.status(), "1 папка  |  3 файла: 2,9 КиБ (3\u{a0}000 байт)");
        v.selected = vec![1];
        assert!(v.status().starts_with("«файл1.txt»  |  1000 байт"));
        v.selected = vec![1, 2];
        assert!(v.status().starts_with("Выделено: 2 объекта: 2,0 КиБ"));
        assert_eq!(
            human_size(mimshel_core::i18n::Language::Ru, 500),
            "500 байт"
        );
        assert_eq!(
            human_size(mimshel_core::i18n::Language::Ru, 74_846),
            "73,1 КиБ"
        );
        assert_eq!(
            human_size(mimshel_core::i18n::Language::En, 500),
            "500 bytes"
        );
        assert_eq!(
            human_size(mimshel_core::i18n::Language::En, 74_846),
            "73.1 KiB"
        );
        assert_eq!(
            human_size(mimshel_core::i18n::Language::Zh, 74_846),
            "73.1 KiB"
        );
        assert_eq!(
            human_size(mimshel_core::i18n::Language::ZhTw, 74_846),
            "73.1 KiB"
        );
        v.set_language(mimshel_core::i18n::Language::En);
        v.selected = vec![];
        assert_eq!(v.status(), "1 folder  |  3 files: 2.9 KiB (3,000 bytes)");
    }

    #[test]
    fn click_select_double_open_and_back() {
        let mut v = view(5);
        let (x, y) = center(&v, 2);
        assert_eq!(v.press(x, y, 1, false, false), Action::Redraw);
        assert_eq!(v.release(x, y), Action::Nothing);
        assert_eq!(v.selected, [2]);
        // Второй щелчок вскоре — двойной: открыть программой.
        match v.press(x, y, 1, false, false) {
            Action::Open(items) => assert_eq!(items[0].name, "файл2.txt"),
            other => panic!("{other:?}"),
        }
        // Двойной щелчок по папке — перейти в неё; «назад» — обратно, и
        // папка, из которой вышли, выделена.
        let (x, y) = center(&v, 0);
        v.press(x, y, 1, false, false);
        assert_eq!(v.press(x, y, 1, false, false), Action::Load);
        assert_eq!(v.dir(), Path::new("/дом/Папка"));
        assert!(v.items().is_empty());
        assert_eq!(v.title(), "Папка - Проводник");
        let k = KeyPress {
            alt: true,
            ..KeyPress::plain(Key::Left)
        };
        assert_eq!(v.key(k), Action::Load);
        assert_eq!(v.dir(), Path::new("/дом"));
        v.set_items(view(5).items.all);
        assert_eq!(v.selected, [0], "выделена папка, из которой вышли");
        assert_eq!(v.key(KeyPress::plain(Key::Right)), Action::Redraw);
        assert_eq!(v.selected, [1]);
    }

    fn enter_address(v: &mut FolderView) -> Action {
        let Action::CheckAddress { request, path } = v.key(KeyPress::plain(Key::Return)) else {
            panic!("expected an address lookup");
        };
        v.address_checked(request, crate::disk::resolve_address(path))
    }

    #[test]
    fn path_and_search_input() {
        let dir = std::env::temp_dir().join(format!("shell-folder-view-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Внутри")).unwrap();
        let mut v = view(12);
        // Поиск: Ctrl+F, набор — видны только подходящие; Esc — все снова.
        let ctrl = |c| KeyPress {
            ctrl: true,
            ..KeyPress::plain(Key::Char(c))
        };
        assert_eq!(v.key(ctrl('f')), Action::Redraw);
        for c in "файл1".chars() {
            v.key(KeyPress::plain(Key::Char(c)));
        }
        let names: Vec<&str> = v.items().iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["файл1.txt", "файл10.txt", "файл11.txt"]);
        assert_eq!(v.key(KeyPress::plain(Key::Escape)), Action::Redraw);
        assert_eq!(v.items().len(), 12);
        // Путь: Ctrl+L, набрать папку, Enter — переход.
        assert_eq!(v.key(ctrl('l')), Action::Redraw);
        for c in dir.join("Внутри").display().to_string().chars() {
            v.key(KeyPress::plain(Key::Char(c)));
        }
        assert_eq!(enter_address(&mut v), Action::Load);
        assert_eq!(v.dir(), dir.join("Внутри").canonicalize().unwrap());
        // Нет такой папки — поле остаётся.
        v.key(ctrl('l'));
        for c in "/нет/такой".chars() {
            v.key(KeyPress::plain(Key::Char(c)));
        }
        assert_eq!(enter_address(&mut v), Action::Redraw);
        assert!(v.input.is_some());
        assert_eq!(
            v.key(ctrl('h')),
            Action::Nothing,
            "пока вводят — не клавиша окна"
        );
        v.key(KeyPress::plain(Key::Escape));
        assert_eq!(v.key(ctrl('h')), Action::ToggleHidden);
        assert!(v.show_hidden());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn path_clipboard_shortcuts_follow_focus_and_layout() {
        let ctrl = |c, shift| KeyPress {
            ctrl: true,
            shift,
            ..KeyPress::plain(Key::Char(c))
        };
        let mut v = view(2);
        assert_eq!(v.key(ctrl('С', true)), Action::CopyText("/дом".into()));
        v.select(Some(1));
        assert_eq!(
            v.key(ctrl('с', true)),
            Action::CopyText("/дом/файл1.txt".into())
        );
        assert!(matches!(v.key(ctrl('c', false)), Action::Copy(_)));
        assert_eq!(v.key(ctrl('v', false)), Action::Paste);
        v.key(ctrl('l', false));
        assert_eq!(v.key(ctrl('с', false)), Action::CopyText("/дом/".into()));
        assert_eq!(v.key(ctrl('м', false)), Action::PasteText);
        assert!(!v.paste_text("первая\nвторая"));
        assert!(v.paste_text("/Мои документы/\r\n"));
        assert!(v.paste_text("текст"));
        v.key(ctrl('ф', false));
        assert_eq!(
            v.key(ctrl('x', false)),
            Action::CopyText("/Мои документы/текст".into())
        );
        assert_eq!(v.input.as_ref().unwrap().1.text(), "");
    }

    #[test]
    fn failed_and_stale_address_requests_preserve_the_editor() {
        use std::io::ErrorKind;
        let mut v = view(1);
        v.start_input(Input::Path);
        v.paste_text("отчёт");
        for (error, key) in [
            (ErrorKind::PermissionDenied, "folder.path_denied"),
            (ErrorKind::NotFound, "folder.path_missing"),
            (ErrorKind::TimedOut, "folder.path_timeout"),
        ] {
            let Action::CheckAddress { request, .. } = v.key(KeyPress::plain(Key::Return)) else {
                panic!()
            };
            assert_eq!(v.key(KeyPress::plain(Key::Return)), Action::Nothing);
            assert_eq!(v.address_checked(request, Err(error)), Action::Redraw);
            assert!(matches!(v.address_state, AddressState::Error(k) if k == key));
            assert_eq!(v.input.as_ref().unwrap().1.text(), "отчёт");
        }
        let Action::CheckAddress { request, .. } = v.key(KeyPress::plain(Key::Return)) else {
            panic!()
        };
        v.paste_text("2");
        assert_eq!(
            v.address_checked(request, Err(ErrorKind::NotFound)),
            Action::Nothing
        );
        assert!(matches!(v.address_state, AddressState::Editing));
        assert_eq!(v.input.as_ref().unwrap().1.text(), "отчёт2");
    }

    #[test]
    fn pasted_file_uri_and_relative_path_reveal_the_file() {
        let root = std::env::temp_dir().join(format!("mimshel-path-{}", std::process::id()));
        let folder = root.join("Моя папка");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(".текст — 1.md");
        std::fs::write(&file, "").unwrap();
        let folder = folder.canonicalize().unwrap();
        let file = file.canonicalize().unwrap();
        let mut v = view(1);
        let uri = mimshel_core::uri::uri_list(std::slice::from_ref(&file));
        for address in [uri.as_str(), ".текст — 1.md"] {
            v.start_input(Input::Path);
            assert!(v.paste_text(address));
            assert_eq!(enter_address(&mut v), Action::Load);
            assert_eq!(v.dir(), folder);
            assert!(v.show_hidden());
            let mut scanned = item(".текст — 1.md", Kind::File);
            scanned.path = file.clone();
            v.set_items(vec![scanned]);
            assert_eq!(v.selected_paths().as_slice(), std::slice::from_ref(&file));
        }
        v.start_input(Input::Path);
        assert!(v.paste_text(".."));
        assert_eq!(enter_address(&mut v), Action::Load);
        assert_eq!(v.dir(), root.canonicalize().unwrap());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn ctrl_shift_band_and_drag() {
        let mut v = view(8);
        let (x1, y1) = center(&v, 1);
        let (x3, y3) = center(&v, 3);
        v.press(x1, y1, 1, false, false);
        v.release(x1, y1);
        v.press(x3, y3, 1, false, true);
        assert_eq!(v.selected, [1, 2, 3], "Shift — от первого до этого");
        v.press(x1, y1, 1, true, false);
        assert_eq!(v.selected, [2, 3], "Ctrl — убрать");
        // Рамка с пустого места (между строками).
        let (cx, cy, _, _) = v.cell(0);
        v.press(cx + 1.0, cy + 1.0, 1, false, false);
        assert!(v.selected.is_empty());
        let (x2, y2) = center(&v, 2);
        assert_eq!(v.motion(x2, y2), Action::Redraw);
        assert_eq!(v.selected, [0, 1, 2]);
        assert_eq!(v.release(x2, y2), Action::Redraw);
        // Перетаскивание: сдвиг больше порога — начать.
        v.press(x2, y2, 1, false, false);
        assert_eq!(v.motion(x2 + 2.0, y2), Action::Nothing);
        assert_eq!(v.motion(x2 + 30.0, y2), Action::DragStart);
        assert_eq!(v.dragged(), Some(2));
        assert_eq!(
            v.motion(x2 + 40.0, y2),
            Action::DragMove {
                x: x2 + 40.0,
                y: y2
            }
        );
        let (fx, fy) = center(&v, 0);
        assert_eq!(v.folder_at(fx, fy, false), Some(0));
        assert_eq!(
            v.folder_at(fx, fy, true),
            None,
            "папку саму в себя не кладём"
        );
        assert!(matches!(v.release(x2 + 40.0, y2), Action::Drop { .. }));
    }

    #[test]
    fn scroll_keys_and_prefix() {
        let mut v = view(200);
        assert!(v.max_scroll() > 0.0);
        assert_eq!(v.press(400.0, 200.0, 5, false, false), Action::Redraw);
        assert_eq!(v.scroll, SCROLL_STEP);
        assert_eq!(v.key(KeyPress::plain(Key::End)), Action::Redraw);
        assert_eq!(v.scroll, v.max_scroll(), "к последнему — прокрутка вниз");
        v.key(KeyPress::plain(Key::Home));
        assert_eq!(v.scroll, 0.0);
        v.key(KeyPress::plain(Key::Char('ф')));
        assert_eq!(v.selected, [1], "к первому на «ф»");
        let ctrl_c = KeyPress {
            ctrl: true,
            ..KeyPress::plain(Key::Char('с'))
        };
        assert!(matches!(v.key(ctrl_c), Action::Copy(p) if p.len() == 1));
        assert!(matches!(v.key(KeyPress::plain(Key::F2)), Action::Rename(_)));
    }

    #[test]
    fn sidebar_sections_and_special_icons() {
        let place = |name: &str, section, removable| Place {
            name: name.into(),
            path: PathBuf::from(format!("/{name}")),
            icon: "folder-symbolic",
            section,
            removable,
            remote: None,
        };
        let mut v = FolderView::new(
            PathBuf::from("/дом"),
            vec![
                place("дом", Section::Places, false),
                place("Корзина", Section::Places, false),
                place("Флешка", Section::Devices, true),
            ],
            (900, 560),
        );
        let rows = v.side_rows();
        assert_eq!(rows.len(), 5, "два заголовка и три места");
        let (fy, _) = rows[4];
        assert_eq!(v.hit(40.0, fy + 5.0), Hit::Place(2));
        assert_eq!(v.hit(SIDEBAR_W - 10.0, fy + 5.0), Hit::Eject(2));
        assert_eq!(
            v.press(SIDEBAR_W - 10.0, fy + 5.0, 1, false, false),
            Action::Eject(PathBuf::from("/Флешка"))
        );
        // A phone that is not mounted yet: a click mounts it, no navigation.
        let mut places = v.places.clone();
        places[2].remote = Some("mtp://Phone/".into());
        places[2].removable = false;
        v.set_places(places);
        assert_eq!(
            v.press(40.0, fy + 5.0, 1, false, false),
            Action::Mount("mtp://Phone/".into())
        );
        assert_eq!(v.dir(), Path::new("/дом"));
        v.set_special(vec![(PathBuf::from("/дом/Папка"), "folder-documents")]);
        v.set_items(view(2).items.all);
        assert_eq!(v.items()[0].icons[0], "folder-documents");
    }

    #[test]
    fn renders() {
        let mut fonts = Fonts::new("Inter");
        let mut icons = Icons::with_dirs("none", vec![], vec![]);
        let mut v = view(30);
        v.selected = vec![1];
        let pm = v.render(&mut fonts, &mut icons);
        assert_eq!((pm.width(), pm.height()), (900, 560));
        // Выделенный значок — на синей подложке (угол над картинкой, не буква).
        let (x, y, _, _) = v.cell(1);
        let p = pm
            .pixel(x as u32 + 8, y as u32 + ICON_TOP as u32)
            .expect("внутри");
        assert!(u16::from(p.blue()) > u16::from(p.red()) + 60, "{p:?}");
    }
}
