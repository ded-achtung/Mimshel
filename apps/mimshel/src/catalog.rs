//! An on-demand chooser shared by Settings and the desktop. It runs in its
//! own process, with no network worker or timer in the desktop service.
mod client;
mod feed;
mod library;
mod preview;
mod providers;
#[cfg(test)]
mod tests;

use client::Media;
use providers::Query;

use crate::platform::{self, Display, Event};
use crate::{desktop_wallpaper, setup};
use mimshel_core::{
    config::Config,
    i18n::{Language, t},
};
use mimshel_settings::view::catalog::{self, Picker, Target};
use mimshel_text::Fonts;
use std::collections::VecDeque;
use std::process::{Command, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Sender},
};
use zeroize::Zeroizing;

const CLASS: &str = "mimshel-catalog";

pub fn open() -> std::io::Result<()> {
    let mut command = Command::new(crate::guard::own_exe());
    command.args(["settings", "catalog"]);
    crate::ui::spawn_detached(command)
}

enum Msg {
    X(Event),
    Action(Target),
    Results(Arc<AtomicBool>, u32, feed::Batch),
    Image(
        Arc<AtomicBool>,
        usize,
        Option<String>,
        Arc<tiny_skia::Pixmap>,
    ),
    Failed(Arc<AtomicBool>, &'static str),
    BrowserFailed(bool),
    Prepared(Arc<AtomicBool>, Box<preview::Ready>),
    Saved(Arc<AtomicBool>, usize),
    Imported(Arc<AtomicBool>, String),
    LoopConnected(Arc<AtomicBool>, Option<u64>),
    Key(client::Result<Option<Zeroizing<String>>>),
    Picked(Result<Option<String>, String>),
    Applied(Result<(), String>),
}

// One running and at most one pending request per lane. Never wait for a
// previous decoder or network operation in a UI event handler.
type Work = Box<dyn FnOnce() + Send>;

struct Network {
    current: Option<Arc<AtomicBool>>,
    pending: Arc<std::sync::Mutex<Option<Work>>>,
    wake: Option<mpsc::SyncSender<()>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Default for Network {
    fn default() -> Self {
        let pending = Arc::new(std::sync::Mutex::new(None::<Work>));
        let queue = pending.clone();
        let (wake, rx) = mpsc::sync_channel(1);
        let worker = std::thread::spawn(move || {
            while rx.recv().is_ok() {
                let work = queue.lock().unwrap().take();
                if let Some(run) = work {
                    run();
                }
            }
        });
        Self {
            current: None,
            pending,
            wake: Some(wake),
            worker: Some(worker),
        }
    }
}

impl Network {
    fn start(
        &mut self,
        tx: &Sender<Msg>,
        work: impl FnOnce(&Sender<Msg>, &Arc<AtomicBool>) -> client::Result<()> + Send + 'static,
    ) {
        self.stop();
        let tx = tx.clone();
        let flag = Arc::new(AtomicBool::new(false));
        self.current = Some(flag.clone());
        *self.pending.lock().unwrap() = Some(Box::new(move || {
            if !flag.load(Ordering::Relaxed)
                && let Err(key) = work(&tx, &flag)
            {
                let _ = tx.send(Msg::Failed(flag, key));
            }
        }));
        // A full channel means the worker already has a wakeup pending.
        let _ = self.wake.as_ref().unwrap().try_send(());
    }

    fn stop(&mut self) {
        if let Some(cancel) = self.current.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.pending.lock().unwrap().take();
    }
}

impl Drop for Network {
    fn drop(&mut self) {
        self.stop();
        self.wake.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn request_key(lang: Language, loops: bool) -> client::Result<Option<Zeroizing<String>>> {
    let auth = if loops {
        "catalog.loop_auth"
    } else {
        "pexels.auth"
    };
    let out = Command::new("zenity")
        .args([
            "--entry",
            "--hide-text",
            if loops {
                "--title=InfinityLooper API"
            } else {
                "--title=Pexels API"
            },
            "--text",
            t(
                lang,
                if loops {
                    "catalog.loop_prompt"
                } else {
                    "pexels.prompt"
                },
            ),
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|_| "wallpaper.picker_failed")?;
    if out.status.code() == Some(1) {
        return Ok(None);
    }
    if !out.status.success() {
        return Err("wallpaper.picker_failed");
    }
    let key = Zeroizing::new(String::from_utf8(out.stdout).map_err(|_| auth)?);
    if !client::valid_key(key.trim()) {
        return Err(auth);
    }
    Ok(Some(key))
}

fn browser(tx: &Sender<Msg>, url: String) {
    let tx = tx.clone();
    std::thread::spawn(move || {
        let mut cmd = Command::new("xdg-open");
        mimshel_apps::launch::without_service_env(&mut cmd);
        let folder = url.starts_with('/');
        if !cmd
            .arg(url)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
        {
            let _ = tx.send(Msg::BrowserFailed(folder));
        }
    });
}

fn apply(path: &str) -> Result<(), String> {
    let key = setup::write_setting("look.wallpaper", path, true).map_err(|err| match err {
        setup::SetError::Value(_, e) | setup::SetError::Write(e) => e,
    })?;
    setup::apply_setting_checked(&key)
}

struct Session {
    network: Network,
    selection: Network,
    motion: Option<preview::Motion>,
    cached: Option<library::Asset>,
    imported: Option<String>,
    catalog: feed::Catalog,
    query: Query,
    local: Vec<String>,
    previews: VecDeque<(String, Arc<tiny_skia::Pixmap>)>,
}

// Compute local keys off the UI thread. A replacement at the same path or
// a same-length edit with a restored mtime invalidates the cached thumbnail.
fn local_key(path: &str) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(path).ok()?;
    Some(format!(
        "file:{}:{}:{}:{}:{}:{path}",
        m.dev(),
        m.ino(),
        m.len(),
        m.ctime(),
        m.ctime_nsec()
    ))
}

impl Session {
    fn remember(&mut self, key: String, image: Arc<tiny_skia::Pixmap>) {
        const LIMIT: usize = 2 * catalog::PER_PAGE * 400 * 225 * 4;
        self.previews.retain(|(old, _)| old != &key);
        self.previews.push_front((key, image));
        let mut bytes = 0;
        self.previews.truncate(2 * catalog::PER_PAGE);
        self.previews.retain(|(_, image)| {
            bytes += image.data().len();
            bytes <= LIMIT
        });
    }

    fn show(&mut self, view: &mut Picker, tx: &Sender<Msg>, n: u32) {
        self.network.stop();
        self.cached = None;
        let clips = self.catalog.page(n);
        view.reset();
        view.page = n;
        view.next = self.catalog.has_page(n + 1) || self.catalog.next.more();
        view.tiles = clips
            .iter()
            .map(|clip| clip.card(self.query.lang))
            .collect();
        let mut pending = Vec::new();
        for (i, clip) in clips.iter().enumerate() {
            let key = match &clip.media {
                Media::Local(path) if !path.starts_with('/') => Some(path.clone()),
                _ => clip.picture.clone(),
            };
            if let Some((_, cached)) = self.previews.iter().find(|(k, _)| Some(k) == key.as_ref()) {
                view.tiles[i].image = Some(cached.clone());
            } else {
                pending.push((i, key, clip.clone()));
            }
        }
        if pending.is_empty() {
            return;
        }
        let cache = self.previews.clone();
        self.network.start(tx, move |tx, cancel| {
            for (i, mut key, clip) in pending {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                if let Media::Local(path) = &clip.media
                    && path.starts_with('/')
                {
                    key = local_key(path);
                    if let Some((_, image)) = cache.iter().find(|(k, _)| Some(k) == key.as_ref()) {
                        let _ = tx.send(Msg::Image(cancel.clone(), i, key, image.clone()));
                        continue;
                    }
                }
                let image = match &clip.media {
                    Media::Local(path) => {
                        desktop_wallpaper::thumb_cancellable(path, 400, 225, cancel)
                    }
                    _ => clip
                        .picture
                        .as_ref()
                        .and_then(|url| client::thumbnail(url, cancel)),
                };
                if let Some(image) = image
                    && !cancel.load(Ordering::Relaxed)
                {
                    let _ = tx.send(Msg::Image(cancel.clone(), i, key, Arc::new(image)));
                }
            }
            Ok(())
        });
    }

    fn load(
        &mut self,
        view: &mut Picker,
        tx: &Sender<Msg>,
        n: u32,
        input: Option<Zeroizing<String>>,
    ) {
        self.network.stop();
        if n == 1 {
            self.catalog = feed::Catalog::default();
            self.query.category = view.category;
            self.query.text = view.query().to_owned();
            self.catalog.next =
                feed::Cursors::first(view.category, view.connected || input.is_some());
        }
        self.cached = None;
        let paths = (n == 1).then(|| {
            let mut list = self.local.clone();
            if view.category == catalog::Category::Local
                && let Some(value) = &self.imported
            {
                list.insert(0, value.clone());
            }
            list
        });
        let cursors = self.catalog.next.clone();
        let q = self.query.clone();
        view.reset();
        view.page = n;
        view.busy = input.is_some();
        view.message = t(q.lang, "catalog.searching").into();
        self.network.start(tx, move |tx, cancel| {
            let batch = feed::fetch(&q, paths, cursors, input, cancel)?;
            let _ = tx.send(Msg::Results(cancel.clone(), n, batch));
            Ok(())
        });
    }
    fn start_selection(&mut self, view: &mut Picker, tx: &Sender<Msg>, action: Target) {
        let Some(i) = view.selected else {
            return;
        };
        let Some(clip) = self.catalog.page(view.page).get(i).cloned() else {
            return;
        };
        let lang = self.query.lang;
        let preview = action == Target::Preview;
        if preview {
            view.set_preview(true);
        } else if matches!(clip.media, Media::Loop { .. }) && !view.loop_connected {
            self.motion = None;
            view.set_preview(false);
            view.sources = true;
            view.message = t(lang, "catalog.web_hint").into();
            return;
        }
        self.selection.stop();
        let cache = self.cached.take();
        view.busy = true;
        view.cancellable = true;
        view.message = t(
            lang,
            if preview {
                "catalog.prepare"
            } else {
                "catalog.downloading"
            },
        )
        .into();
        self.selection.start(tx, move |tx, cancel| {
            let msg = if preview {
                let staged = library::preview(&clip, lang, cache.as_ref(), cancel)?;
                Msg::Prepared(
                    cancel.clone(),
                    Box::new(preview::Ready::open(staged, cancel)?),
                )
            } else {
                library::download(&clip, lang, cache.as_ref(), cancel)?;
                Msg::Saved(cancel.clone(), i)
            };
            let _ = tx.send(msg);
            Ok(())
        });
    }

    fn next_event(&mut self, view: &mut Picker, rx: &mpsc::Receiver<Msg>) -> Option<Msg> {
        if view.playing
            && let Some(motion) = &mut self.motion
        {
            match rx.recv_timeout(motion.delay()) {
                Ok(msg) => return Some(msg),
                Err(mpsc::RecvTimeoutError::Disconnected) => return None,
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
            let mut target = Target::Redraw;
            let tick = motion.tick();
            let done = motion.done() || tick.is_err();
            match tick {
                Ok(Some(image)) => view.frame = Some(image),
                Ok(None) if !done => target = Target::Ignore,
                Ok(None) => {}
                Err(key) => {
                    view.message = t(self.query.lang, key).into();
                    self.cached = None;
                }
            }
            if done {
                self.motion = None;
                view.playing = false;
            }
            return Some(Msg::Action(target));
        }
        rx.recv().ok()
    }
}

pub fn window(d: &Arc<Display>, config: &Config) -> platform::Result<()> {
    if d.raise_app_window(CLASS) {
        return Ok(());
    }
    let lang = config.language.resolve();
    let connected = client::key_path().is_ok_and(|p| p.is_file());
    let mut view = Picker::new(lang, connected);
    view.loop_connected = client::loop_key_path().is_ok_and(|p| p.is_file());
    let _ = library::ensure(lang);
    let mut fonts = Fonts::new(&config.font);
    let win = d.create_app_window(CLASS, t(lang, "catalog.title"), catalog::SIZE, catalog::MIN)?;
    win.show(d)?;
    let (tx, rx) = mpsc::channel();
    {
        let d = d.clone();
        let tx = tx.clone();
        std::thread::spawn(move || {
            while let Ok(event) = d.next_event() {
                if tx.send(Msg::X(event)).is_err() {
                    return;
                }
            }
            let _ = tx.send(Msg::Action(Target::Close));
        });
    }
    let mut session = Session {
        network: Network::default(),
        selection: Network::default(),
        cached: None,
        motion: None,
        imported: None,
        query: Query {
            lang,
            category: view.category,
            text: String::new(),
        },
        catalog: feed::Catalog::default(),
        previews: VecDeque::new(),
        local: mimshel_core::wallpaper::gallery(
            &config.wallpaper,
            &config.wallpaper_picture,
            &config.wallpaper_video,
        ),
    };
    let mut new_key = None;
    let mut applying = false;
    let mut dirty = true;
    session.load(&mut view, &tx, 1, None);
    loop {
        if dirty {
            let size = win.size(d).unwrap_or(catalog::SIZE);
            win.present(d, &view.render(size, &mut fonts))?;
            d.sync()?;
            dirty = false;
        }
        let Some(first) = session.next_event(&mut view, &rx) else {
            break;
        };
        for msg in std::iter::once(first).chain(rx.try_iter()) {
            use Target::*;
            let action = match msg {
                Msg::X(event) => match event {
                    Event::Expose { .. } | Event::Configure { .. } => Redraw,
                    Event::Close { .. } => Close,
                    Event::Button {
                        x, y, button: 1, ..
                    } => view.click(x.into(), y.into()),
                    Event::Motion { x, y, .. } => view.motion(x.into(), y.into()),
                    Event::Leave { .. } => view.motion(-1., -1.),
                    Event::Key(k) => view.key(k),
                    _ => Ignore,
                },
                Msg::Action(a) => a,
                Msg::Key(Ok(Some(key))) => {
                    if view.category == catalog::Category::Local {
                        view.browse(catalog::Category::All);
                    }
                    new_key = Some(key);
                    Search
                }
                Msg::Key(Ok(None)) | Msg::Picked(Ok(None)) => {
                    view.busy = false;
                    view.message.clear();
                    Redraw
                }
                Msg::Results(flag, ..)
                | Msg::Image(flag, ..)
                | Msg::Failed(flag, ..)
                | Msg::Prepared(flag, ..)
                | Msg::Saved(flag, ..)
                | Msg::Imported(flag, ..)
                | Msg::LoopConnected(flag, ..)
                    if flag.load(Ordering::Relaxed) =>
                {
                    continue;
                }
                Msg::Failed(_, key) | Msg::Key(Err(key)) => {
                    view.cancellable = false;
                    view.busy = false;
                    view.message = t(lang, key).into();
                    Redraw
                }
                Msg::BrowserFailed(folder) => {
                    view.message = t(
                        lang,
                        if folder {
                            "catalog.folder_failed"
                        } else {
                            "catalog.open_failed"
                        },
                    )
                    .into();
                    Redraw
                }
                Msg::Results(_, n, mut batch) => {
                    if batch.connected {
                        view.busy = false;
                        view.connected = true;
                        view.sources = false;
                    }
                    let warning = batch.warning.take();
                    session.catalog.append(batch);
                    let n = if session.catalog.has_page(n) {
                        n
                    } else {
                        n.saturating_sub(1).max(1)
                    };
                    session.show(&mut view, &tx, n);
                    if let Some(path) = session.imported.take()
                        && session
                            .catalog
                            .page(n)
                            .first()
                            .is_some_and(|clip| clip.media == Media::Local(path))
                    {
                        view.selected = Some(0);
                        view.message = t(lang, "catalog.ready").into();
                    }
                    if let Some(warning) = warning {
                        view.message = warning;
                    }
                    Redraw
                }
                Msg::Image(_, i, key, image) => {
                    if let Some(tile) = view.tiles.get_mut(i) {
                        if let Some(key) = key {
                            session.remember(key, image.clone());
                        }
                        tile.image = Some(image);
                    }
                    Redraw
                }
                Msg::Prepared(_, ready) => {
                    let preview::Ready {
                        asset,
                        image,
                        motion,
                    } = *ready;
                    session.cached = Some(asset);
                    session.motion = motion;
                    view.playing = session.motion.is_some();
                    view.frame = image;
                    view.busy = false;
                    view.cancellable = false;
                    view.message.clear();
                    Redraw
                }
                Msg::Saved(_, i) => {
                    if let Some(tile) = view.tiles.get_mut(i) {
                        tile.saved = true;
                        tile.detail = t(lang, "catalog.saved").into();
                    }
                    view.busy = false;
                    view.cancellable = false;
                    view.message = t(lang, "catalog.ready").into();
                    Redraw
                }
                Msg::LoopConnected(_, remaining) => {
                    view.busy = false;
                    if let Some(left) = remaining {
                        view.loop_connected = true;
                        view.message = format!("{} · {left}", t(lang, "catalog.remaining"));
                    }
                    Redraw
                }
                Msg::Picked(Ok(Some(value))) => {
                    session.selection.stop();
                    view.cancellable = true;
                    view.message = t(lang, "catalog.prepare").into();
                    session.selection.start(&tx, move |tx, cancel| {
                        let path = library::import(&value, lang, cancel)?;
                        let _ = tx.send(Msg::Imported(cancel.clone(), path));
                        Ok(())
                    });
                    Redraw
                }
                Msg::Imported(_, path) => {
                    view.busy = false;
                    view.cancellable = false;
                    session.imported = Some(path);
                    Category(catalog::Category::Local)
                }
                Msg::Applied(Ok(())) => {
                    applying = false;
                    Close
                }
                Msg::Picked(Err(e)) | Msg::Applied(Err(e)) => {
                    applying = false;
                    view.busy = false;
                    view.message = e;
                    Redraw
                }
            };
            if action == Ignore {
                continue;
            }
            dirty = true;
            match action {
                Close if !applying => {
                    win.destroy(d)?;
                    return Ok(());
                }
                Site => {
                    let q = Query {
                        lang,
                        category: view.category,
                        text: view.query().to_owned(),
                    };
                    browser(&tx, client::website(lang, &q.pexels()));
                }
                Website(url) => browser(&tx, url.into()),
                GetKey => browser(&tx, "https://www.pexels.com/api/".into()),
                Credit(i) => {
                    if let Some(url) = session
                        .catalog
                        .page(view.page)
                        .get(i)
                        .and_then(|c| c.page.as_ref())
                    {
                        browser(&tx, url.clone());
                    }
                }
                Forget | ForgetLoop => {
                    let loops = action == ForgetLoop;
                    let path = if loops {
                        client::loop_key_path()
                    } else {
                        client::key_path()
                    };
                    if let Ok(path) = path
                        && std::fs::remove_file(path)
                            .err()
                            .is_none_or(|e| e.kind() == std::io::ErrorKind::NotFound)
                    {
                        view.message.clear();
                        if loops {
                            view.loop_connected = false;
                        } else {
                            view.connected = false;
                            session.load(&mut view, &tx, 1, None);
                        }
                    } else {
                        view.message = t(lang, "catalog.storage").into();
                    }
                }
                ConnectLoop => {
                    session.selection.stop();
                    view.busy = true;
                    view.message.clear();
                    session.selection.start(&tx, move |tx, cancel| {
                        let left = request_key(lang, true)?
                            .map(|key| client::connect(key.trim(), cancel))
                            .transpose()?;
                        let _ = tx.send(Msg::LoopConnected(cancel.clone(), left));
                        Ok(())
                    });
                }
                EnterKey | Downloads => {
                    view.busy = true;
                    view.message.clear();
                    let tx = tx.clone();
                    std::thread::spawn(move || {
                        let result = if action == EnterKey {
                            Msg::Key(request_key(lang, false))
                        } else {
                            Msg::Picked(desktop_wallpaper::choose_in(lang, true, "DOWNLOAD"))
                        };
                        let _ = tx.send(result);
                    });
                }
                Folder => {
                    if let Ok(path) = library::ensure(lang)
                        && let Some(value) = path.to_str()
                    {
                        browser(&tx, value.to_owned());
                    } else {
                        view.message = t(lang, "catalog.folder_failed").into();
                    }
                }
                Category(cat) => {
                    view.browse(cat);
                    session.load(&mut view, &tx, 1, None);
                }
                Search => session.load(&mut view, &tx, 1, new_key.take()),
                Prev | Next => {
                    let n = if action == Prev {
                        view.page.saturating_sub(1).max(1)
                    } else {
                        view.page + 1
                    };
                    if session.catalog.has_page(n) {
                        session.show(&mut view, &tx, n);
                    } else if session.catalog.next.more() {
                        session.load(&mut view, &tx, n, None);
                    }
                }
                Back | Cancel => {
                    session.selection.stop();
                    session.motion = None;
                    view.busy = false;
                    view.cancellable = false;
                    view.set_preview(false);
                }
                Playback => {
                    if session.motion.is_some() {
                        view.playing = !view.playing;
                        view.paused = !view.playing;
                    } else {
                        session.start_selection(&mut view, &tx, Preview);
                    }
                }
                Preview | Download => session.start_selection(&mut view, &tx, action),
                Apply => {
                    let Some(i) = view.selected else {
                        continue;
                    };
                    let Some(clip) = session.catalog.page(view.page).get(i) else {
                        continue;
                    };
                    let Some(value) = library::saved(clip, lang) else {
                        view.tiles[i] = clip.card(lang);
                        view.message = t(lang, "catalog.retrieve").into();
                        continue;
                    };
                    session.motion = None;
                    view.playing = false;
                    view.busy = true;
                    applying = true;
                    view.message = t(lang, "settings.applying").into();
                    let tx = tx.clone();
                    std::thread::spawn(move || {
                        let result = if desktop_wallpaper::valid(&value) {
                            apply(&value)
                        } else {
                            Err(t(lang, "wallpaper.invalid").into())
                        };
                        let _ = tx.send(Msg::Applied(result));
                    });
                }
                _ => {}
            }
        }
    }
    Ok(())
}
