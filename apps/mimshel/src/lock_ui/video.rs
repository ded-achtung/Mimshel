//! Optional video behind the lock UI. The decoder only receives a file
//! and an off-screen output. The lock window always owns the final image.

use super::{Config, Display, Fonts, Frame, Instant, Layout, Pixmap, Popup, log, platform};
use crate::live_wallpaper::{Change, Live};

pub(super) struct Video {
    live: Live,
    target: platform::Background,
    overlay: Option<Pixmap>,
    asleep: Option<bool>,
    dirty: bool,
    next_frame: Option<Instant>,
}

/// Discard the optional renderer on any failure. The caller redraws the
/// opaque poster with the current input state and keeps the existing grab.
pub(super) fn attempt<T>(f: impl FnOnce() -> platform::Result<T>) -> Option<T> {
    match mimshel_core::crash::catch(std::panic::AssertUnwindSafe(f)) {
        Ok(Ok(value)) => return Some(value),
        Ok(Err(e)) => log(&format!("видео на экране блокировки недоступно: {e}")),
        Err(_) => log("сбой видео на экране блокировки, оставляю статичный фон"),
    }
    None
}

impl Video {
    pub(super) fn new(c: &Config, popup: &Popup, layout: &Layout) -> Option<Self> {
        let mut video = Self {
            live: Live::for_lock(c)?,
            target: popup.lock_background()?,
            overlay: None,
            asleep: None,
            dirty: false,
            next_frame: None,
        };
        video.resize(layout);
        Some(video)
    }

    pub(super) fn resize(&mut self, layout: &Layout) {
        self.overlay = None;
        self.dirty = false;
        self.next_frame = None;
        self.live
            .reset(vec![(0, 0, layout.w as u32, layout.h as u32)]);
        self.live.ready = true;
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        if self.dirty
            && let Some(next) = self.next_frame
        {
            return Some(self.live.deadline.map_or(next, |t| t.min(next)));
        }
        self.live.deadline
    }

    pub(super) fn expose(&mut self) {
        self.dirty = true;
        self.next_frame = None;
    }

    pub(super) fn check_power(&mut self, d: &Display) {
        self.asleep = Some(d.screen_asleep());
    }

    pub(super) fn movie_frame(&mut self) {
        self.live.buffer_updated();
        self.dirty = true;
    }

    pub(super) fn showing(&self) -> bool {
        self.live.has_video()
    }

    /// Return true only on a transition between still and video. All other
    /// frames keep the server-side clock, avatar and password field.
    pub(super) fn tick(
        &mut self,
        d: &Display,
        file: &str,
        secured: bool,
    ) -> platform::Result<bool> {
        let before = self.showing();
        let play = secured && !*self.asleep.get_or_insert_with(|| d.screen_asleep());
        let now = Instant::now();
        let change = self
            .live
            .tick(file, false, false, play, Some(&self.target), now);
        if self.showing() != before {
            self.dirty = false;
            self.next_frame = None;
            return Ok(true);
        }
        // A sink may paint several rectangles per frame. Composite the
        // latest pixels once at the configured rate. Controls bypass this
        // deadline so even a 1 fps movie never slows down typing.
        if change == Change::Video || self.dirty && self.next_frame.is_none_or(|t| t <= now) {
            self.present(d)?;
        }
        Ok(false)
    }

    fn present(&mut self, d: &Display) -> platform::Result<()> {
        self.dirty = false;
        self.next_frame = self
            .live
            .direct_interval()
            .map(|delay| Instant::now() + delay);
        self.live.present(d, &self.target)
    }

    pub(super) fn controls(
        &mut self,
        d: &Display,
        layout: &Layout,
        user: &str,
        state: &Frame,
        fonts: &mut Fonts,
    ) -> platform::Result<()> {
        if self.overlay.is_none() {
            self.overlay = mimshel_setup::lock::video_overlay(layout, user, fonts);
        }
        let base = self.overlay.as_ref().ok_or("Missing video overlay")?;
        let frame =
            mimshel_lock::frame(layout, base, state, fonts).ok_or("Missing lock controls")?;
        self.target.set_wallpaper(d, &frame, true)?;
        self.present(d)
    }
}
