//! Only the selected preview runs. Keep one bounded decoder and stop it
//! after a short sample, on Back, or when the catalog closes.
use super::{client::Result, library::Asset};
use crate::{desktop_wallpaper, live_wallpaper::Player};
use mimshel_core::wallpaper;
use mimshel_wallpaper::{Style, scenes};
use std::sync::mpsc::TryRecvError;
use std::time::{Duration, Instant};
use tiny_skia::{IntSize, Pixmap};

const STEP: Duration = Duration::from_millis(100);
const LENGTH: Duration = Duration::from_secs(20);
const INVALID: &str = "wallpaper.invalid";

pub struct Ready {
    pub asset: Asset,
    pub image: Option<Pixmap>,
    pub motion: Option<Motion>,
}

impl Ready {
    pub fn open(asset: Asset, cancel: &std::sync::atomic::AtomicBool) -> Result<Self> {
        let value = &asset.value;
        let mut image = None;
        let source = if wallpaper::video(value) {
            Some(Source::Video(Player::preview(value).ok_or(INVALID)?))
        } else if wallpaper::live(value) {
            let style = Style::parse(value).ok_or(INVALID)?;
            Some(Source::Scene(
                style,
                mimshel_wallpaper::draw(style, 640, 360).ok_or(INVALID)?,
            ))
        } else {
            image =
                Some(desktop_wallpaper::thumb_cancellable(value, 960, 540, cancel).ok_or(INVALID)?);
            None
        };
        let motion = source.map(|source| Motion {
            source,
            next: Instant::now(),
            elapsed: Duration::ZERO,
            received: false,
        });
        Ok(Self {
            asset,
            image,
            motion,
        })
    }
}

enum Source {
    Video(Player),
    Scene(Style, Pixmap),
}

pub struct Motion {
    source: Source,
    next: Instant,
    elapsed: Duration,
    received: bool,
}

impl Motion {
    pub fn delay(&self) -> Duration {
        self.next.saturating_duration_since(Instant::now())
    }

    pub fn done(&self) -> bool {
        self.elapsed >= LENGTH
    }

    pub fn tick(&mut self) -> Result<Option<Pixmap>> {
        let now = Instant::now();
        if self.next > now {
            return Ok(None);
        }
        self.next = now + STEP;
        self.elapsed += STEP;
        let frame = match &mut self.source {
            Source::Video(player) => match player.next_frame() {
                Ok(frame) => {
                    let (w, h) = frame.size;
                    let size = IntSize::from_wh(w.into(), h.into()).ok_or(INVALID)?;
                    Pixmap::from_vec(frame.data, size).ok_or(INVALID)?
                }
                Err(TryRecvError::Empty)
                    if self.received || self.elapsed < Player::STARTUP + Duration::from_secs(4) =>
                {
                    return Ok(None);
                }
                _ => return Err(INVALID),
            },
            Source::Scene(style, base) => {
                let mut frame = base.clone();
                for light in scenes::lights(*style, (0, 0, 640, 360), self.elapsed.as_secs_f32()) {
                    light.paint(&mut frame, (0, 0));
                }
                frame
            }
        };
        // Startup latency, including driver compilation, is not preview time.
        if !self.received {
            self.elapsed = STEP;
        }
        self.received = true;
        Ok(Some(frame))
    }
}
