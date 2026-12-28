//! Окно рабочего стола: тип `_NET_WM_WINDOW_TYPE_DESKTOP` (оконный менеджер
//! держит его под всеми окнами, на всех рабочих столах, без рамки) во весь
//! экран. Обои — картинка на стороне X-сервера, она же фон окна: сервер сам
//! перерисовывает стол, когда его открывают окна, а служба не держит у себя
//! картинку во весь экран.

use crate::MovieLayer;
use std::cell::Cell;
use std::sync::atomic::Ordering;
use x11rb::protocol::damage::{ConnectionExt as _, ReportLevel};

use tiny_skia::Pixmap;
use x11rb::connection::Connection;
use x11rb::protocol::render::{
    Color, ConnectionExt as _, CreatePictureAux, PictOp, Repeat, Transform,
};
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ConfigureWindowAux, ConnectionExt as _, CreateGCAux,
    CreateWindowAux, EventMask, PropMode, Rectangle, StackMode, Window, WindowClass,
};
use x11rb::wrapper::ConnectionExt as _;

use crate::{Display, Result, put_pixmap};

/// Цвет стола, пока обои не готовы (ARGB, непрозрачный).
const PLAIN: u32 = 0xFF1E_1B3A;

pub struct DesktopWindow {
    window: Window,
    gc: u32,
    /// The lock popup keeps its own solid background even during playback.
    lock: bool,
    /// Картинка обоев на сервере (её освобождаем, когда ставим новую).
    wallpaper: Cell<Option<u32>>,
    movie: Cell<Option<Movie>>,
}

impl Display {
    /// Servers without DPMS have no display power state to report.
    pub fn screen_asleep(&self) -> bool {
        use x11rb::protocol::dpms::{ConnectionExt as _, DPMSMode};
        self.conn
            .dpms_info()
            .ok()
            .and_then(|r| r.reply().ok())
            .is_some_and(|info| info.state && info.power_level != DPMSMode::ON)
    }

    /// Создаёт окно рабочего стола (пока скрытое).
    pub fn create_desktop(&self) -> Result<DesktopWindow> {
        let window = self.conn.generate_id()?;
        // Движение с нажатой кнопкой — для перетаскивания значков.
        // И клавиши — когда стол активен (по нему щёлкнули).
        let events = EventMask::BUTTON_PRESS
            | EventMask::BUTTON_RELEASE
            | EventMask::BUTTON_MOTION
            | EventMask::KEY_PRESS;
        self.conn.create_window(
            32,
            window,
            self.root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_OUTPUT,
            self.visual,
            &CreateWindowAux::new()
                .background_pixel(PLAIN)
                .border_pixel(0)
                .colormap(self.colormap)
                .event_mask(events),
        )?;
        let a = &self.atoms;
        self.conn.change_property8(
            PropMode::REPLACE,
            window,
            AtomEnum::WM_CLASS,
            AtomEnum::STRING,
            b"desktop\0Mimshel\0",
        )?;
        self.conn.change_property8(
            PropMode::REPLACE,
            window,
            AtomEnum::WM_NAME,
            AtomEnum::STRING,
            "Рабочий стол".as_bytes(),
        )?;
        self.conn.change_property32(
            PropMode::REPLACE,
            window,
            a._NET_WM_WINDOW_TYPE,
            AtomEnum::ATOM,
            &[a._NET_WM_WINDOW_TYPE_DESKTOP],
        )?;
        self.conn.change_property32(
            PropMode::REPLACE,
            window,
            a._NET_WM_STATE,
            AtomEnum::ATOM,
            &[
                a._NET_WM_STATE_STICKY,
                a._NET_WM_STATE_SKIP_TASKBAR,
                a._NET_WM_STATE_SKIP_PAGER,
            ],
        )?;
        self.conn.change_property32(
            PropMode::REPLACE,
            window,
            a._NET_WM_DESKTOP,
            AtomEnum::CARDINAL,
            &[u32::MAX],
        )?;
        // Принимать файлы, перетащенные из Проводника.
        self.enable_drop(window)?;
        let gc = self.conn.generate_id()?;
        self.conn.create_gc(gc, window, &CreateGCAux::new())?;
        self.conn.flush()?;
        Ok(DesktopWindow::new(window, gc, false))
    }
}

impl crate::Popup {
    /// Reuse the already mapped lock window and its GC. No new top-level
    /// window, focus change, input grab or change to the window background.
    pub fn lock_background(&self) -> DesktopWindow {
        DesktopWindow::new(self.window, self.gc, true)
    }
}

impl DesktopWindow {
    fn new(window: Window, gc: u32, lock: bool) -> Self {
        Self {
            window,
            gc,
            lock,
            wallpaper: Cell::new(None),
            movie: Cell::new(None),
        }
    }

    pub fn id(&self) -> u32 {
        self.window
    }

    /// Во весь экран, под всеми окнами, на экране.
    pub fn show(&self, d: &Display) -> Result<()> {
        let (w, h) = d.screen_pixels();
        d.conn.configure_window(
            self.window,
            &ConfigureWindowAux::new()
                .x(0)
                .y(0)
                .width(u32::from(w))
                .height(u32::from(h))
                .stack_mode(StackMode::BELOW),
        )?;
        d.conn.map_window(self.window)?;
        d.conn.flush()?;
        Ok(())
    }

    /// Hide and show again, for the window manager to take the window anew:
    /// over other programs' desktop windows (our icons on a video
    /// wallpaper). xfwm4 drops every stacking request of a desktop-type
    /// window, ours or theirs (clientMoveResizeWindow), but puts a newly
    /// mapped one on top of the desktop layer without focusing it
    /// (clientFocusNew); it gives the window its sticky and skip-taskbar
    /// state again from the type.
    pub fn remap(&self, d: &Display) -> Result<()> {
        d.conn.unmap_window(self.window)?;
        d.conn.map_window(self.window)?;
        d.conn.flush()?;
        Ok(())
    }

    /// Поставить обои: картинка в пикселях экрана (левый верхний угол — к углу
    /// экрана).
    pub fn set_wallpaper(&self, d: &Display, image: &Pixmap) -> Result<()> {
        self.set_layer(d, image, false)
    }

    /// The video layer is kept transparent until compositing the next frame.
    pub fn set_layer(&self, d: &Display, image: &Pixmap, movie: bool) -> Result<()> {
        if self.lock && !movie {
            return Err("The lock window only accepts video overlays".into());
        }
        let (w, h) = (image.width(), image.height());
        let (Ok(pw), Ok(ph)) = (u16::try_from(w), u16::try_from(h)) else {
            return Ok(());
        };
        if pw == 0 || ph == 0 {
            return Ok(());
        }
        // A clock or password update doesn't require a new damage listener.
        if self.lock
            && let Some(m) = self.movie.get()
            && m.screen == (pw, ph)
            && let Some(overlay) = self.wallpaper.get()
        {
            return put_pixmap(d, overlay, self.gc, image);
        }
        let pixmap = d.conn.generate_id()?;
        d.conn.create_pixmap(32, pixmap, self.window, pw, ph)?;
        put_pixmap(d, pixmap, self.gc, image)?;
        if let Some(old) = self.movie.take() {
            old.free(d)?;
        }
        if !movie {
            d.conn.change_window_attributes(
                self.window,
                &ChangeWindowAttributesAux::new().background_pixmap(pixmap),
            )?;
            d.conn.clear_area(false, self.window, 0, 0, 0, 0)?;
        }
        if let Some(old) = self.wallpaper.replace(Some(pixmap)) {
            d.conn.free_pixmap(old)?;
        }
        d.conn.flush()?;
        Ok(())
    }

    /// Заменить часть обоев картинкой `image` (в пикселях) с левым верхним
    /// углом в `x`, `y` — например, клетку значка, который выделили. Весь
    /// экран заново не отправляется.
    pub fn update(&self, d: &Display, image: &Pixmap, x: i32, y: i32) -> Result<()> {
        self.update_many(d, std::iter::once((image, x, y)))
    }

    /// One flush per animation frame even when dozens of lights move.
    pub fn update_many<'a>(
        &self,
        d: &Display,
        patches: impl IntoIterator<Item = (&'a Pixmap, i32, i32)>,
    ) -> Result<()> {
        let Some(pixmap) = self.wallpaper.get() else {
            return Ok(());
        };
        for (image, x, y) in patches {
            crate::put_at(d, pixmap, self.gc, image, x, y)?;
            if self.movie.get().is_none() {
                d.conn.clear_area(
                    false,
                    self.window,
                    x as i16,
                    y as i16,
                    image.width() as u16,
                    image.height() as u16,
                )?;
            }
        }
        d.conn.flush()?;
        Ok(())
    }
}

/// Render scales the server-side pixmap under the already painted icons.
/// Native playback borrows a pixmap. FFmpeg supplies BGRA bytes for upload.
#[derive(Clone, Copy)]
struct Movie {
    size: (u16, u16),
    screen: (u16, u16),
    source: u32,
    damage: Option<u32>,
    front: u32,
    src: u32,
    dst: u32,
    icons: u32,
}

impl Movie {
    fn new(
        d: &Display,
        window: u32,
        overlay: u32,
        size: (u16, u16),
        layer: Option<&MovieLayer>,
    ) -> Result<Self> {
        let c = &d.conn;
        let formats = c.render_query_pict_formats()?.reply()?;
        let picture_format = |visual| {
            formats
                .screens
                .iter()
                .flat_map(|s| &s.depths)
                .flat_map(|dep| &dep.visuals)
                .find(|v| v.visual == visual)
                .map(|v| v.format)
                .ok_or("Missing video picture format")
        };
        let format = picture_format(d.visual)?;
        let (source, src_format, damage) = if let Some(layer) = layer {
            let rgb = picture_format(layer.visual)?;
            c.damage_query_version(1, 1)?.reply()?;
            let damage = c.generate_id()?;
            c.damage_create(damage, layer.id(), ReportLevel::RAW_RECTANGLES)?
                .check()?;
            (layer.pixmap, rgb, Some(damage))
        } else {
            (c.generate_id()?, format, None)
        };
        let m = Self {
            size,
            screen: d.screen_pixels(),
            source,
            damage,
            front: c.generate_id()?,
            src: c.generate_id()?,
            dst: c.generate_id()?,
            icons: c.generate_id()?,
        };
        let (w, h) = m.screen;
        if let Some(id) = damage {
            d.movie_damage.store(id, Ordering::Release);
        } else {
            c.create_pixmap(32, m.source, window, size.0, size.1)?;
        }
        c.create_pixmap(32, m.front, window, w, h)?;
        c.render_create_picture(
            m.src,
            m.source,
            src_format,
            &CreatePictureAux::new().repeat(Repeat::PAD),
        )?;
        c.render_set_picture_filter(m.src, b"bilinear", &[])?;
        c.render_create_picture(m.dst, m.front, format, &CreatePictureAux::new())?;
        c.render_create_picture(m.icons, overlay, format, &CreatePictureAux::new())?;
        Ok(m)
    }
    fn free(self, d: &Display) -> Result<()> {
        for pic in [self.src, self.dst, self.icons] {
            d.conn.render_free_picture(pic)?;
        }
        if let Some(damage) = self.damage {
            d.movie_damage.store(0, Ordering::Release);
            // The server can already have discarded the watched window.
            let _ = d.conn.damage_destroy(damage)?.check();
        } else {
            d.conn.free_pixmap(self.source)?;
        }
        d.conn.free_pixmap(self.front)?;
        Ok(())
    }
}

impl DesktopWindow {
    pub fn present_movie(
        &self,
        d: &Display,
        frame: &[u8],
        size: (u16, u16),
        monitors: &[(i32, i32, u32, u32)],
    ) -> Result<()> {
        if size.0 == 0
            || size.1 == 0
            || frame.len() != usize::from(size.0) * usize::from(size.1) * 4
        {
            return Err("Invalid frame dimensions".into());
        }
        self.compose_movie(d, size, monitors, Some(frame), None)
    }

    pub fn present_layer(
        &self,
        d: &Display,
        layer: &MovieLayer,
        monitors: &[(i32, i32, u32, u32)],
    ) -> Result<()> {
        self.compose_movie(d, layer.size, monitors, None, Some(layer))
    }

    fn compose_movie(
        &self,
        d: &Display,
        size: (u16, u16),
        monitors: &[(i32, i32, u32, u32)],
        frame: Option<&[u8]>,
        layer: Option<&MovieLayer>,
    ) -> Result<()> {
        let Some(overlay) = self.wallpaper.get() else {
            return Ok(());
        };
        let c = &d.conn;
        let mut bind = false;
        let m = match self.movie.get() {
            Some(m) if m.size == size && m.damage.map(|_| m.source) == layer.map(|l| l.pixmap) => m,
            old => {
                if let Some(m) = old {
                    self.movie.set(None);
                    m.free(d)?;
                }
                let m = Movie::new(d, self.window, overlay, size, layer)?;
                self.movie.set(Some(m));
                bind = true;
                m
            }
        };
        if let Some(bytes) = frame {
            crate::put_bgra(d, m.source, self.gc, bytes, usize::from(size.0), 0, 0)?;
        }
        let (sw, sh) = m.screen;
        // Establish an opaque destination before the first copy. A native
        // 24-bit surface replaces it fully. FFmpeg may supply transparent
        // pixels, so composite each such frame over fresh opaque black.
        if self.lock && (bind || frame.is_some()) {
            let fill = c.render_fill_rectangles(
                PictOp::SRC,
                m.dst,
                Color {
                    red: 0,
                    green: 0,
                    blue: 0,
                    alpha: u16::MAX,
                },
                &[Rectangle {
                    x: 0,
                    y: 0,
                    width: sw,
                    height: sh,
                }],
            )?;
            if bind {
                fill.check()?;
            }
        }
        let (fw, fh) = (f64::from(size.0), f64::from(size.1));
        for &(x, y, w, h) in monitors {
            if w == 0 || h == 0 {
                continue;
            }
            let k = (fw / f64::from(w)).min(fh / f64::from(h));
            let fixed = |x: f64| (x * 65536.).round() as i32;
            c.render_set_picture_transform(
                m.src,
                Transform {
                    matrix11: fixed(k),
                    matrix12: 0,
                    matrix13: fixed((fw - f64::from(w) * k) * 0.5),
                    matrix21: 0,
                    matrix22: fixed(k),
                    matrix23: fixed((fh - f64::from(h) * k) * 0.5),
                    matrix31: 0,
                    matrix32: 0,
                    matrix33: 65536,
                },
            )?;
            c.render_composite(
                if self.lock { PictOp::OVER } else { PictOp::SRC },
                m.src,
                0u32,
                m.dst,
                0,
                0,
                0,
                0,
                x as i16,
                y as i16,
                w as u16,
                h as u16,
            )?;
        }
        c.render_composite(PictOp::OVER, m.icons, 0u32, m.dst, 0, 0, 0, 0, 0, 0, sw, sh)?;
        if self.lock {
            c.copy_area(m.front, self.window, self.gc, 0, 0, 0, 0, sw, sh)?;
            c.flush()?;
            return Ok(());
        }
        if bind {
            c.change_window_attributes(
                self.window,
                &ChangeWindowAttributesAux::new().background_pixmap(m.front),
            )?;
        }
        c.clear_area(false, self.window, 0, 0, 0, 0)?;
        c.flush()?;
        Ok(())
    }
}
