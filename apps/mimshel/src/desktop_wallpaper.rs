//! Обои рабочего стола: рисовальщик (только последний заказ;
//! фон блокировки — когда выбор успокоился), обои по мониторам, миниатюры
//! для окна «Обои», выбор своей картинки и запись выбора в настройки.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use mimshel_core::{
    i18n::{Language, t},
    wallpaper,
};
use mimshel_icons::Fit;
use tiny_skia::{Pixmap, PixmapPaint, Transform};

use crate::desktop_ui::DesktopMsg;
use crate::ui::Msg;

/// Пока выбор обоев не успокоился, фон экрана блокировки не рисуем.
const LOCK_DELAY: Duration = Duration::from_millis(1500);

/// Рисовальщик обоев берёт только последний заказ. Пока сохраняется фон
/// блокировки, следующий выбор можно сразу показать на рабочем столе.
pub(crate) type WallpaperOrder = (String, (u32, u32), Vec<(i32, i32, u32, u32)>);

pub(crate) fn painter(tx: Sender<Msg>) -> Sender<WallpaperOrder> {
    let (orders, rx) = std::sync::mpsc::channel::<WallpaperOrder>();
    let (lock, pending) = std::sync::mpsc::channel::<(String, u32, u32)>();
    std::thread::spawn(move || {
        while let Ok(mut last) = pending.recv() {
            while let Ok(newer) = pending.recv_timeout(LOCK_DELAY) {
                last = newer;
            }
            let (value, w, h) = last;
            mimshel_setup::lock::background(&value, w.into(), h.into());
        }
    });
    std::thread::spawn(move || {
        while let Ok(order) = rx.recv() {
            // Заказы, пришедшие, пока ждали, — остаётся только последний.
            let (value, (sw, sh), monitors) = rx.try_iter().last().unwrap_or(order);
            let start = Instant::now();
            if let Some(image) = compose(&value, sw, sh, &monitors) {
                let msg = DesktopMsg::Wallpaper(value.clone(), image, start.elapsed());
                if tx.send(Msg::Desktop(Box::new(msg))).is_err() {
                    return;
                }
            }
            let _ = lock.send((value, sw, sh));
        }
    });
    orders
}

/// File selection is shared by Settings, the desktop and folder menus.
pub(crate) fn choose(lang: Language, movie: bool) -> Result<Option<String>, String> {
    choose_in(lang, movie, if movie { "VIDEOS" } else { "PICTURES" })
}

pub(crate) fn choose_in(lang: Language, movie: bool, dir: &str) -> Result<Option<String>, String> {
    let (title, filter, mask) = if movie {
        (
            "wallpaper.video_title",
            "wallpaper.videos",
            "*.mp4 *.MP4 *.mkv *.MKV *.webm *.WEBM *.mov *.MOV *.m4v *.M4V",
        )
    } else {
        (
            "wallpaper.pick_title",
            "wallpaper.pick_filter",
            "*.png *.PNG *.jpg *.JPG *.jpeg *.JPEG *.webp *.WEBP *.svg *.SVG",
        )
    };
    let folder = if dir == "DOWNLOAD" {
        mimshel_folder::places::downloads_dir()
    } else {
        Command::new("xdg-user-dir")
            .arg(dir)
            .output()
            .ok()
            .and_then(|o| String::from_utf8(o.stdout).ok())
            .map(|s| PathBuf::from(s.trim()))
    }
    .filter(|dir| dir.is_dir());
    let error = || t(lang, "wallpaper.picker_failed").to_string();
    let out = Command::new("zenity")
        .args(folder.map(|p| format!("--filename={}/", p.display())))
        .arg("--file-selection")
        .arg(format!("--title={}", t(lang, title)))
        .arg(format!("--file-filter={} | {mask}", t(lang, filter)))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|_| error())?;
    if out.status.code() == Some(1) {
        return Ok(None);
    }
    if !out.status.success() {
        return Err(error());
    }
    let path = String::from_utf8(out.stdout).map_err(|_| error())?;
    let value = path.trim_end_matches('\n');
    if value.is_empty() || movie != wallpaper::video(value) {
        return Err(t(lang, "wallpaper.invalid").into());
    }
    Ok(Some(value.to_owned()))
}

pub(crate) fn thumb(value: &str, tw: u32, th: u32) -> Option<Pixmap> {
    thumb_cancellable(value, tw, th, &std::sync::atomic::AtomicBool::new(false))
}

pub(crate) fn thumb_cancellable(
    value: &str,
    tw: u32,
    th: u32,
    cancel: &std::sync::atomic::AtomicBool,
) -> Option<Pixmap> {
    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    if let Some(style) = mimshel_wallpaper::Style::parse(value) {
        let mut pm = mimshel_wallpaper::draw(style, tw, th)?;
        for light in mimshel_wallpaper::scenes::lights(style, (0, 0, tw, th), 0.72) {
            light.paint(&mut pm, (0, 0));
        }
        return Some(pm);
    }
    if !wallpaper::supported(std::path::Path::new(value)) {
        return None;
    }
    let file = std::path::Path::new(value);
    if wallpaper::video(value)
        || file
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("webp"))
    {
        return mimshel_setup::movie::thumbnail(file, tw, th, cancel);
    }
    mimshel_icons::render_file(file, tw, th, Fit::Cover)
}

pub(crate) fn valid(value: &str) -> bool {
    if wallpaper::video(value) {
        // A poster is published atomically only after FFmpeg decodes a frame.
        // Its key changes with the source file. Do not decode and resize the
        // large PNG again on every click just to discard the tiny preview.
        return mimshel_setup::movie::poster(std::path::Path::new(value)).is_some();
    }
    mimshel_wallpaper::Style::parse(value).is_some() || thumb(value, 96, 60).is_some()
}

pub(crate) fn set_file(path: PathBuf, lang: Language) {
    std::thread::spawn(move || {
        let Some(value) = path.to_str().filter(|v| valid(v)) else {
            crate::desktop_files::error(t(lang, "wallpaper.invalid"));
            return;
        };
        match crate::setup::write_setting("look.wallpaper", value, true) {
            Ok(key) => {
                if let Err(e) = crate::setup::apply_setting_checked(&key) {
                    crate::desktop_files::error(&e);
                }
            }
            Err(_) => crate::desktop_files::error(t(lang, "wallpaper.invalid")),
        }
    });
}

pub(crate) fn pick_file(tx: Sender<Msg>, lang: Language, movie: bool) {
    std::thread::spawn(move || {
        let result = choose(lang, movie).and_then(|value| {
            if value.as_deref().is_none_or(valid) {
                Ok(value)
            } else {
                Err(t(lang, "wallpaper.invalid").into())
            }
        });
        let _ = tx.send(Msg::Desktop(Box::new(DesktopMsg::Picked(result))));
    });
}

/// Обои во весь экран `sw`×`sh` пикселей: на каждом мониторе — свои под его
/// размер (свои обои рисуются под размер один раз и хранятся). `None` —
/// нарисовать не вышло (останется ровный цвет).
fn compose(value: &str, sw: u32, sh: u32, monitors: &[(i32, i32, u32, u32)]) -> Option<Pixmap> {
    // Геометрия поступает из RandR; отдельный процесс xrandr не нужен.
    let fallback = [(0, 0, sw, sh)];
    let monitors = if monitors.is_empty() {
        &fallback[..]
    } else {
        monitors
    };
    let render = |(w, h): (u32, u32)| {
        let file = mimshel_setup::parts::wallpaper_file(value, w.into(), h.into());
        if let Some(style) = mimshel_wallpaper::Style::parse(value) {
            // Generated posters already have the required resolution.
            return file
                .and_then(|path| Pixmap::load_png(path).ok())
                .filter(|pm| pm.width() == w && pm.height() == h)
                .or_else(|| mimshel_wallpaper::draw(style, w, h));
        }
        file.and_then(|path| mimshel_icons::render_file(&path, w, h, Fit::Cover))
            .or_else(|| {
                eprintln!("Cannot read wallpaper {value}, using the built-in background");
                mimshel_wallpaper::draw(mimshel_wallpaper::Style::Space, w, h)
            })
    };
    if monitors == [(0, 0, sw, sh)] {
        return render((sw, sh));
    }
    let mut out = Pixmap::new(sw.max(1), sh.max(1))?;
    out.fill(tiny_skia::Color::from_rgba8(0x1e, 0x1b, 0x3a, 0xff));
    for &(x, y, w, h) in monitors {
        let Some(image) = render((w, h)) else {
            continue;
        };
        out.draw_pixmap(
            x,
            y,
            image.as_ref(),
            &PixmapPaint::default(),
            Transform::identity(),
            None,
        );
    }
    Some(out)
}
