//! On-demand still capture. The shell holds neither frames nor a polling
//! timer between invocations. A separate owner serves the last copied image.
mod area;
mod editor;
mod panel;
mod storage;

use crate::platform::{self, Capability, Display, Event, Result};
use area::Rect;
use mimshel_text::Fonts;
use panel::{Brush, Layout, PreviewAction};
use std::fs::{File, TryLockError};
use std::io;
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{
    Arc,
    mpsc::{self, Receiver, RecvTimeoutError},
};
use std::time::{Duration, Instant};
use storage::Preferences;
use tiny_skia::Pixmap;

const HELP:&str="mimshel screenshot [--full | --area | --window | --active] [--copy] [--delay 0|5|10] [--no-preview]
  Без аргументов   панель выбора
  --full           сразу снять весь экран
  --area           выделить область мышью
  --window         выбрать окно щелчком
  --active         снять активное окно
  --copy           только в буфер обмена
  --delay          таймер в секундах
  --no-preview     без миниатюры

  1, 2, 3          весь экран, окно, область
  Стрелки          сдвинуть рамку на пиксель, с Shift на 10
  Enter            снять
  Ctrl+C           скопировать без сохранения файла
  Esc              закрыть меню или отменить снимок";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    Screen,
    Window,
    Area,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Destination {
    Pictures,
    Desktop,
    Clipboard,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Target {
    Screen,
    Area(Rect),
    Window(u32),
}

#[derive(Debug, Default)]
struct Args {
    mode: Option<Mode>,
    active: bool,
    copy: bool,
    delay: Option<u8>,
    hide_preview: bool,
}

impl Args {
    fn parse(args: &[String]) -> Option<Self> {
        let mut opts = Self::default();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--full" | "--area" | "--window" | "--active" if opts.mode.is_none() => {
                    opts.active = arg == "--active";
                    opts.mode = Some(match arg.as_str() {
                        "--area" => Mode::Area,
                        "--full" => Mode::Screen,
                        _ => Mode::Window,
                    });
                }
                "--copy" => opts.copy = true,
                "--no-preview" => opts.hide_preview = true,
                "--delay" => {
                    opts.delay = Some(match args.next()?.as_str() {
                        "0" => 0,
                        "5" => 5,
                        "10" => 10,
                        _ => return None,
                    })
                }
                _ => return None,
            }
        }
        Some(opts)
    }
}

pub fn run(args: &[String]) -> i32 {
    if args == ["--clipboard-owner"] {
        return if storage::serve().is_ok() { 0 } else { 1 };
    }
    if args == ["--help"] || args == ["-h"] {
        mimshel_setup::cli_println!("{HELP}");
        return 0;
    }
    let Some(opts) = Args::parse(args) else {
        eprintln!("{HELP}");
        return 2;
    };
    match capture(opts) {
        Ok(()) => 0,
        Err(e) => {
            let title = mimshel_core::i18n::language_from_config().text("shot.error");
            eprintln!("{title}: {e}");
            let _ = Command::new("notify-send")
                .args(["-i", "camera-photo", "--", title, &e.to_string()])
                .status();
            1
        }
    }
}

/// A second press dismisses an existing preview, selection or countdown
/// before reading the desktop. The private runtime file contains one byte.
struct Session {
    d: Arc<Display>,
    events: Receiver<Event>,
    lock: File,
    layout: Layout,
}

impl Session {
    fn start(scale: f32) -> Result<Self> {
        let display = std::env::var("DISPLAY")
            .unwrap_or_default()
            .replace('/', "_");
        let path =
            crate::ipc::socket_path()?.with_file_name(format!("mimshel-screenshot-{display}.lock"));
        let lock = File::options()
            .create(true)
            .truncate(false)
            .mode(0o600)
            .read(true)
            .write(true)
            .open(path)?;
        let start = Instant::now();
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(TryLockError::WouldBlock) if start.elapsed() < Duration::from_secs(3) => {
                    lock.write_all_at(&[1], 0)?;
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(TryLockError::WouldBlock) => return Err("Панель снимков уже открыта".into()),
                Err(TryLockError::Error(e)) => return Err(e.into()),
            }
        }
        lock.write_all_at(&[0], 0)?;
        if start.elapsed() >= Duration::from_millis(20) {
            settle();
        }
        let d = Arc::new(Display::connect()?);
        if !d.can(Capability::ScreenCapture) {
            return Err("Снимки доступны в сеансе X11".into());
        }
        let (w, h) = d.screen_pixels();
        let screen = Rect::new(0, 0, w.into(), h.into());
        let pointer = d
            .pointer_position()
            .map_or((0, 0), |(x, y)| (x.into(), y.into()));
        let monitor = d
            .monitors()
            .into_iter()
            .map(Rect::from_frame)
            .filter_map(|r| r.clip(screen))
            .find(|r| r.contains(pointer))
            .unwrap_or(screen);
        let layout = Layout::new(monitor, scale);
        let (tx, events) = mpsc::sync_channel(256);
        let display = d.clone();
        std::thread::spawn(move || {
            while let Ok(event) = display.next_event() {
                if tx.send(event).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            d,
            events,
            lock,
            layout,
        })
    }

    fn next(&self, timeout: Duration) -> Result<Option<Event>> {
        match self.events.recv_timeout(timeout) {
            Ok(ev) => Ok(Some(ev)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err("Соединение с экраном закрыто".into()),
        }
    }

    fn cancelled(&self) -> io::Result<bool> {
        let mut byte = [0];
        self.lock.read_exact_at(&mut byte, 0)?;
        Ok(byte[0] != 0 || mimshel_setup::lock::screen_locked())
    }

    fn delay(&self, seconds: u8, brush: &mut Brush<'_>) -> Result<bool> {
        let d = &self.d;
        let popup = d.create_popup("screenshot-timer")?;
        let monitor = self.layout.monitor;
        let end = Instant::now() + Duration::from_secs(u64::from(seconds));
        let mut last = 0;
        let take = loop {
            if self.cancelled()? {
                break false;
            }
            let wait = end.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                break true;
            }
            let left = wait.as_secs_f32().ceil() as u8;
            if last != left {
                let frame = panel::countdown(brush, left, seconds).ok_or("Таймер")?;
                if last == 0 {
                    let x = monitor.x + (monitor.w - frame.width() as i32) / 2;
                    popup.show_passive(
                        d,
                        x as i16,
                        (monitor.y + 40) as i16,
                        frame.width() as u16,
                        frame.height() as u16,
                    )?;
                }
                popup.present(d, &frame)?;
                last = left;
            }
            match self.next(wait.min(Duration::from_millis(100)))? {
                Some(Event::Button { window, .. }) if window == popup.id() => break false,
                Some(Event::Expose { window }) if window == popup.id() => last = 0,
                _ => {}
            }
        };
        popup.hide_passive(d)?;
        d.sync()?;
        settle();
        Ok(take)
    }

    fn preview(
        &self,
        brush: &mut Brush<'_>,
        image: &Pixmap,
        png: &[u8],
        path: Option<&Path>,
    ) -> Result<()> {
        let monitor = self.layout.monitor;
        let d = &self.d;
        let popup = d.create_popup("screenshot-preview")?;
        let mut copied = path.is_none();
        let mut hot = None;
        let mut dirty = true;
        let mut shown = false;
        let mut until = Instant::now() + Duration::from_secs(if copied { 2 } else { 6 });
        while Instant::now() < until && !self.cancelled()? {
            if dirty {
                let frame = panel::preview(brush, image, copied, hot).ok_or("Миниатюра")?;
                if !shown {
                    let x = monitor.right() - frame.width() as i32 - 22;
                    let y = monitor.bottom() - frame.height() as i32 - 26;
                    popup.show_passive(
                        d,
                        x as i16,
                        y as i16,
                        frame.width() as u16,
                        frame.height() as u16,
                    )?;
                    shown = true;
                }
                popup.present(d, &frame)?;
                dirty = false;
            }
            let hit = |x: i16, y: i16| {
                panel::preview_hit(
                    (self.layout.logical(x.into()), self.layout.logical(y.into())),
                    copied,
                )
            };
            match self.next(Duration::from_millis(100))? {
                Some(Event::Button {
                    window,
                    x,
                    y,
                    button,
                }) if window == popup.id() => {
                    if button != 1 {
                        break;
                    }
                    match hit(x, y) {
                        PreviewAction::Close => break,
                        PreviewAction::Open => {
                            if let Some(path) = path {
                                Command::new("xdg-open")
                                    .arg(path)
                                    .stdin(Stdio::null())
                                    .stdout(Stdio::null())
                                    .stderr(Stdio::null())
                                    .spawn()?;
                            }
                            break;
                        }
                        PreviewAction::Copy => {
                            storage::copy(png, path)?;
                            copied = true;
                            dirty = true;
                            hot = None;
                            until = Instant::now() + Duration::from_millis(1200);
                        }
                    }
                }
                Some(Event::Motion { window, x, y } | Event::Enter { window, x, y })
                    if window == popup.id() && !copied =>
                {
                    let next = Some(hit(x, y));
                    dirty = hot != next;
                    hot = next;
                    until = Instant::now() + Duration::from_secs(6);
                }
                Some(Event::Leave { window } | Event::Expose { window })
                    if window == popup.id() =>
                {
                    hot = None;
                    dirty = true
                }
                _ => {}
            }
        }
        popup.hide_passive(d)?;
        d.sync()
    }
}

// Let a compositing window manager finish the unmap before a fresh read.
fn settle() {
    std::thread::sleep(Duration::from_millis(85));
}

fn capture(opts: Args) -> Result<()> {
    if mimshel_setup::lock::screen_locked() {
        return Ok(());
    }
    let config = crate::ui::load_config();
    let lang = config.language.resolve();
    let scale = config.scale.unwrap_or_else(platform::system_scale);
    let session = Session::start(scale)?;
    let d = &session.d;
    let mut prefs = Preferences::load();
    let mut fonts = match lang {
        mimshel_core::i18n::Language::Zh | mimshel_core::i18n::Language::ZhTw => {
            Fonts::new(&config.font)
        }
        _ => Fonts::with_fallback(&config.font),
    };
    let mut brush = Brush {
        fonts: &mut fonts,
        lang,
        k: session.layout.scale,
    };
    let mut frozen = None;
    if session.cancelled()? {
        return Ok(());
    }
    let (target, copy) = if opts.active {
        (
            Target::Window(d.active_window().ok_or("Нет активного окна")?),
            false,
        )
    } else if opts.mode == Some(Mode::Screen) {
        (Target::Screen, false)
    } else {
        let source = d.capture_screen()?;
        let before = prefs;
        let selected = editor::select(&session, &mut brush, &source, &mut prefs, opts.mode)?;
        let Some(selected) = selected else {
            // Menu choices apply even if the user dismisses the selection.
            prefs.mode = before.mode;
            prefs.area = before.area;
            if prefs != before {
                prefs.save()?;
            }
            return Ok(());
        };
        if let Err(e) = prefs.save() {
            eprintln!("Параметры снимков: {e}");
        }
        frozen = Some(source);
        selected
    };
    let delay = opts.delay.unwrap_or(prefs.delay);
    if delay > 0 {
        frozen = None;
        if !session.delay(delay, &mut brush)? {
            return Ok(());
        }
    }
    if session.cancelled()? {
        return Ok(());
    }
    let image = match target {
        Target::Window(window) => {
            if frozen.is_some() {
                drop(frozen);
                settle();
            }
            if session.cancelled()? {
                return Ok(());
            }
            if !d.viewable(window) {
                return Err("Окно уже закрыто или свёрнуто".into());
            }
            d.capture_window(window)
                .ok_or("Не удалось получить изображение окна")?
        }
        Target::Area(_) | Target::Screen => {
            let screen = match frozen {
                Some(image) => image,
                None => d.capture_screen()?,
            };
            if let Target::Area(r) = target {
                let bounds = Rect::new(0, 0, screen.width() as i32, screen.height() as i32);
                if r.clip(bounds) != Some(r) {
                    return Err("Изменился размер экрана".into());
                }
                r.pixels()
                    .and_then(|rect| screen.clone_rect(rect))
                    .ok_or("Пустая область")?
            } else {
                screen
            }
        }
    };
    if mimshel_setup::lock::screen_locked() {
        return Ok(());
    }
    let png = image.encode_png()?;
    let path = if copy || opts.copy || prefs.destination == Destination::Clipboard {
        storage::copy(&png, None)?;
        None
    } else {
        let path = storage::save_png(&png, prefs.destination, lang)?;
        if prefs.auto_copy
            && let Err(e) = storage::copy(&png, Some(&path))
        {
            let _ = Command::new("notify-send")
                .args([
                    "-i",
                    "camera-photo",
                    "--",
                    lang.text("shot.copy_error"),
                    &e.to_string(),
                ])
                .status();
        }
        mimshel_setup::cli_println!("{}", path.display());
        Some(path)
    };
    if prefs.preview && !opts.hide_preview {
        session.preview(&mut brush, &image, &png, path.as_deref())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cli_rejects_ambiguous_modes_and_delays() {
        let parse =
            |s: &str| Args::parse(&s.split_whitespace().map(str::to_string).collect::<Vec<_>>());
        for input in ["--window --area", "--delay", "--delay 90", "--unknown"] {
            assert!(parse(input).is_none());
        }
        let args = parse("--active --copy --delay 0 --no-preview").unwrap();
        assert!(args.active && args.copy && args.hide_preview);
        assert_eq!(args.delay, Some(0));
    }
}
