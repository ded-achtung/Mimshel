//! The UI's existing deadline loop drives both effects and video. No timer
//! for still pictures, explicit pause, obscured desktops or external players.
mod direct;

use crate::platform::{self, Background, Display, MovieLayer};
use direct::Direct;
use mimshel_core::{config::Config, wallpaper};
use mimshel_setup::movie::Decoder;
use mimshel_wallpaper::{
    Style,
    scenes::{self, Light},
};
use std::io::Read;
use std::path::Path;
use std::process::{Child, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};
use tiny_skia::IntRect;

type Monitor = (i32, i32, u32, u32);

#[derive(Default)]
pub struct Live {
    pub monitors: Vec<Monitor>,
    pub lights: Vec<Light>,
    pub deadline: Option<Instant>,
    pub covered: bool,
    pub frame: Option<Frame>,
    pub ready: bool,
    pub play: bool,
    pub external: bool,
    pub picture: String,
    pub movie: String,
    smooth: bool,
    resolution: String,
    decoder: String,
    fps: u32,
    preparation: Option<mimshel_setup::playback::Preparation>,
    using_copy: bool,
    pause_battery: bool,
    pause_covered: bool,
    last: Option<Instant>,
    elapsed: Duration,
    check: Option<Instant>,
    on_lock_screen: bool,
    locked: bool,
    battery: bool,
    failed: bool,
    player: Option<Player>,
    direct: Option<Box<Direct>>,
    tried_direct: bool,
}

pub struct Frame {
    pub data: Vec<u8>,
    pub size: (u16, u16),
}

/// As in Ded.-Got's frame contract, an unchanged frame must never
/// cause a presentation. An independent icon edit can still request one.
#[derive(Debug, PartialEq)]
pub enum Change {
    Unchanged,
    Regions(Vec<IntRect>),
    Video,
    Poster,
}

impl Live {
    /// Only the dedicated lock UI can play while the desktop is suspended.
    /// External players and built-in scenes keep their static lock poster.
    pub fn for_lock(c: &Config) -> Option<Self> {
        if !c.wallpaper_lock
            || !c.wallpaper_play
            || c.wallpaper_external
            || !wallpaper::video(&c.wallpaper)
        {
            return None;
        }
        let mut live = Self {
            on_lock_screen: true,
            ..Self::default()
        };
        live.configure(c);
        Some(live)
    }

    pub fn configure(&mut self, c: &Config) {
        self.play = c.wallpaper_play;
        self.external = c.wallpaper_external;
        if self.resolution != c.wallpaper_resolution
            || self.fps != c.wallpaper_fps
            || self.decoder != c.wallpaper_decoder
            || self.smooth != c.wallpaper_smooth
        {
            self.player = None;
            self.direct = None;
            self.tried_direct = false;
            self.preparation = None;
            self.using_copy = false;
        }
        self.smooth = c.wallpaper_smooth;
        self.resolution.clone_from(&c.wallpaper_resolution);
        self.fps = c.wallpaper_fps;
        self.decoder.clone_from(&c.wallpaper_decoder);
        self.pause_battery = c.wallpaper_battery;
        self.pause_covered = c.pause_video;
        self.picture.clone_from(&c.wallpaper_picture);
        self.movie.clone_from(&c.wallpaper_video);
        self.check = None;
        self.deadline = None;
        self.failed = false;
    }

    pub fn direct_layer(&self) -> Option<&MovieLayer> {
        self.direct.as_ref().filter(|p| p.started).map(|p| &p.layer)
    }

    pub fn has_video(&self) -> bool {
        self.frame.is_some() || self.direct_layer().is_some()
    }

    pub fn direct_interval(&self) -> Option<Duration> {
        self.direct
            .as_ref()
            .filter(|p| p.started)
            .map(|p| Duration::from_secs_f64(1.0 / f64::from(p.fps)))
    }

    pub fn present(&self, d: &Display, target: &Background) -> platform::Result<()> {
        if let Some(layer) = self.direct_layer() {
            target.present_layer(d, layer, &self.monitors)
        } else if let Some(frame) = &self.frame {
            target.present_movie(d, &frame.data, frame.size, &self.monitors)
        } else {
            Ok(())
        }
    }

    pub fn buffer_updated(&mut self) {
        if let Some(p) = &mut self.direct {
            p.damage = Instant::now();
        }
    }

    pub fn failed_presentation(&mut self) {
        if self.direct.take().is_some() {
            self.deadline = Some(Instant::now());
        } else {
            self.fail();
        }
    }

    pub fn active_decoder(&self) -> Option<&'static str> {
        if self.direct_layer().is_some() {
            return Some("vaapi-gl");
        }
        self.player
            .as_ref()
            .filter(|p| p.started)
            .map(|p| p.decoder.name())
    }

    fn paused(&mut self, now: Instant) {
        // Keep detecting a worker exit while paused.
        if self.direct.is_none() {
            self.deadline = None;
        } else if let Some(p) = &mut self.direct
            && (p.playing || self.deadline.is_none_or(|t| t <= now))
        {
            if p.poll(false, now) {
                self.deadline = Some(now + Duration::from_secs(2));
            } else {
                self.direct = None;
                self.deadline = None;
            }
        }
        if let Some(player) = &mut self.player {
            player.waiting = None;
        }
        if self.preparation.as_ref().is_some_and(|p| p.running()) {
            self.preparation = None;
        }
        self.last = None;
    }

    pub fn reset(&mut self, monitors: Vec<Monitor>) {
        self.ready = false;
        self.direct = None;
        self.tried_direct = false;
        self.monitors = monitors;
        self.lights.clear();
        self.frame = None;
        self.player = None;
        self.preparation = None;
        self.using_copy = false;
        self.elapsed = Duration::ZERO;
        self.last = None;
        self.check = None;
        self.deadline = None;
        self.failed = false;
    }

    pub fn fail(&mut self) {
        self.direct = None;
        self.preparation = None;
        self.using_copy = false;
        self.player = None;
        self.frame = None;
        self.failed = true;
        self.deadline = None;
    }

    pub fn tick(
        &mut self,
        name: &str,
        external: bool,
        overlay: bool,
        can_play: bool,
        desktop: Option<&Background>,
        now: Instant,
    ) -> Change {
        let mut changed = Change::Unchanged;
        if external {
            self.direct = None;
            self.tried_direct = false;
            self.preparation = None;
            self.using_copy = false;
            self.player = None;
            self.frame = None;
        }
        if !self.ready
            || external
            || self.failed
            || !self.play
            || !wallpaper::live(name)
            || !can_play && wallpaper::video(name)
            || overlay
            || self.pause_covered && self.covered
        {
            self.paused(now);
            return changed;
        }
        let suspended = self.locked || self.pause_battery && self.battery;
        let resume = !suspended && self.direct.as_ref().is_some_and(|p| !p.playing);
        if !resume && self.deadline.is_some_and(|t| t > now) {
            return changed;
        }
        if self.check.is_none_or(|t| t <= now) {
            self.locked = !self.on_lock_screen && mimshel_setup::lock::screen_locked();
            let battery = crate::status::read_battery().is_some_and(|b| b.state == "discharging");
            if self.battery != battery {
                self.preparation = None;
                if self.decoder == "auto"
                    && self
                        .player
                        .as_ref()
                        .is_some_and(|p| p.decoder != Decoder::select("auto", battery))
                {
                    self.player = None;
                    self.using_copy = false;
                }
            }
            self.battery = battery;
            self.check = Some(now + Duration::from_secs(2));
        }
        if self.locked || self.pause_battery && self.battery {
            self.paused(now);
            self.deadline = self.check;
            return changed;
        }
        let fps = wallpaper::rate(self.fps, self.smooth, self.battery);
        self.deadline = Some(now + Duration::from_secs_f64(1.0 / f64::from(fps)));
        if wallpaper::video(name) {
            let Some(&(_, _, w, h)) = self.monitors.first() else {
                self.fail();
                return Change::Unchanged;
            };
            let size = frame_size(w, h, &self.resolution, self.smooth && !self.battery);
            if self
                .direct
                .as_ref()
                .is_some_and(|p| p.fps != fps || p.size != size)
            {
                self.direct = None;
                self.tried_direct = false;
            }
            // Try the native sink at most once per file/profile. Missing plugins,
            // driver errors and lost frame notifications all use the existing player.
            if !self.tried_direct
                && self.player.is_none()
                && self.monitors.len() == 1
                && let Some(desktop) = desktop
            {
                self.tried_direct = true;
                let decoder = Decoder::select(&self.decoder, self.battery);
                self.direct = Direct::start(desktop, name, &decoder, size, fps);
            }
            if let Some(p) = &mut self.direct {
                if p.poll(true, now) {
                    // The GStreamer pipeline has its own frame clock.
                    self.deadline =
                        Some(now + Duration::from_millis(if p.started { 750 } else { 16 }));
                    return changed;
                }
                self.direct = None;
                eprintln!("Direct wallpaper output unavailable, using FFmpeg");
            }
            if self
                .player
                .as_ref()
                .is_none_or(|p| p.fps != fps || p.size != size)
            {
                self.player = Player::start(
                    name,
                    fps,
                    size,
                    "bgra",
                    Decoder::select(&self.decoder, self.battery),
                );
                self.preparation = None;
                self.using_copy = false;
            }
            // The GPU already shrinks frames before transfer. Transcoding
            // the same movie in parallel would waste CPU and disk space.
            if !self.using_copy
                && (self.resolution != "auto" || self.fps != 0)
                && self
                    .player
                    .as_ref()
                    .is_some_and(|p| p.decoder == Decoder::Cpu)
            {
                let task = self.preparation.get_or_insert_with(|| {
                    // Reuse a prepared copy on the lock screen, but leave
                    // transcoding to the desktop.
                    mimshel_setup::playback::Preparation::start(
                        name,
                        size,
                        fps,
                        !self.battery && !self.on_lock_screen,
                    )
                });
                if let Some(path) = task.ready()
                    && let Some(player) = Player::start(&path, fps, size, "bgra", Decoder::Cpu)
                {
                    self.player = Some(player);
                    self.using_copy = true;
                }
            }
            match self.player.as_mut().map(Player::next_frame) {
                Some(Ok(frame)) => {
                    if let Some(old) = self.frame.replace(frame)
                        && old.size == size
                        && let Some(p) = &self.player
                    {
                        let _ = p.recycle.try_send(old.data);
                    }
                    changed = Change::Video;
                }
                Some(Err(TryRecvError::Empty)) => {}
                _ if self.using_copy => {
                    self.using_copy = false;
                    self.player = Player::start(name, fps, size, "bgra", Decoder::Cpu);
                    if self.player.is_none() {
                        self.fail();
                        return Change::Poster;
                    }
                }
                _ => {
                    eprintln!("Video wallpaper unavailable, showing the still frame");
                    if self.frame.is_some() {
                        changed = Change::Poster;
                    }
                    self.fail();
                }
            }
        } else if let Some(style) = Style::parse(name) {
            if let Some(t) = self.last.replace(now) {
                self.elapsed += now
                    .saturating_duration_since(t)
                    .min(Duration::from_millis(250));
            }
            let time = self.elapsed.as_secs_f32();
            let next: Vec<_> = self
                .monitors
                .iter()
                .flat_map(|&m| scenes::lights(style, m, time))
                .collect();
            let rects = damage(&self.lights, &next);
            if !rects.is_empty() {
                changed = Change::Regions(rects);
            }
            self.lights = next;
        }
        changed
    }
}

// Combine nearby old and new light footprints. A meteor can disappear or
// respawn on a different monitor, so never union distant rectangles.
fn damage(old: &[Light], new: &[Light]) -> Vec<IntRect> {
    let mut dirty = Vec::with_capacity(new.len() + 1);
    for i in 0..old.len().max(new.len()) {
        if old.get(i) == new.get(i) {
            continue;
        }
        let a = old.get(i).and_then(|l| l.bounds());
        let b = new.get(i).and_then(|l| l.bounds());
        if let (Some(a), Some(b)) = (a, b)
            && a.intersect(&b).is_some()
            && let Some(r) = IntRect::from_ltrb(
                a.left().min(b.left()),
                a.top().min(b.top()),
                a.right().max(b.right()),
                a.bottom().max(b.bottom()),
            )
        {
            dirty.push(r);
        } else {
            dirty.extend(a);
            dirty.extend(b);
        }
    }
    dirty
}

// Preserve monitor aspect ratio and use even dimensions. Named resolutions
// cap the short side in either orientation; "auto" keeps legacy long edges.
fn frame_size(w: u32, h: u32, resolution: &str, smooth: bool) -> (u16, u16) {
    let long = w.max(h).max(1) as f32;
    let short = w.min(h).max(1) as f32;
    let k = match resolution {
        "screen" => 1.,
        s if s.ends_with('p') => {
            s.trim_end_matches('p').parse::<u32>().unwrap_or(360) as f32 / short
        }
        _ => (if smooth { 960. } else { 640. }) / long,
    }
    .min(1.)
    .min(4096. / long)
    .min(2160. / short);
    let even = |n: u32| (n as f32 * k).round().max(2.) as u16 & !1;
    (even(w), even(h))
}

pub(crate) struct Player {
    child: Child,
    source: std::path::PathBuf,
    decoder: Decoder,
    format: &'static str,
    fps: u32,
    size: (u16, u16),
    rx: Receiver<Frame>,
    recycle: std::sync::mpsc::SyncSender<Vec<u8>>,
    started: bool,
    waiting: Option<Instant>,
}

impl Player {
    pub(crate) fn preview(name: &str) -> Option<Self> {
        let config = mimshel_core::config::load();
        let battery = crate::status::read_battery().is_some_and(|b| b.state == "discharging");
        Self::start(
            name,
            10,
            (640, 360),
            "rgba",
            Decoder::select(&config.wallpaper_decoder, battery),
        )
    }

    // NVIDIA may compile its CUDA filters on first use with a cold disk cache.
    // Once frames are flowing, a long gap should fall back much sooner.
    pub(crate) const STARTUP: Duration = Duration::from_secs(12);

    pub(crate) fn next_frame(&mut self) -> Result<Frame, TryRecvError> {
        let timeout = if !self.started && self.decoder == Decoder::Nvdec {
            Self::STARTUP
        } else {
            Duration::from_secs(4)
        };
        match self.rx.try_recv() {
            Ok(frame) => {
                self.started = true;
                self.waiting = None;
                Ok(frame)
            }
            Err(e) if self.decoder == Decoder::Cpu => Err(e),
            Err(TryRecvError::Empty)
                if self.waiting.get_or_insert_with(Instant::now).elapsed() < timeout =>
            {
                Err(TryRecvError::Empty)
            }
            Err(_) => {
                // A successful spawn does not prove that the codec, driver
                // and hardware filter work. Only retry once, on the CPU.
                eprintln!(
                    "Wallpaper decoder {} unavailable, using CPU",
                    self.decoder.name()
                );
                *self = Self::open(&self.source, self.fps, self.size, self.format, Decoder::Cpu)
                    .ok_or(TryRecvError::Disconnected)?;
                Err(TryRecvError::Empty)
            }
        }
    }

    fn start(
        name: &str,
        fps: u32,
        size: (u16, u16),
        format: &'static str,
        decoder: Decoder,
    ) -> Option<Self> {
        let hardware = decoder != Decoder::Cpu;
        let path = Path::new(name);
        let player = Self::open(path, fps, size, format, decoder);
        if player.is_none() && hardware {
            return Self::open(path, fps, size, format, Decoder::Cpu);
        }
        player
    }

    fn open(
        path: &Path,
        fps: u32,
        size: (u16, u16),
        format: &'static str,
        decoder: Decoder,
    ) -> Option<Self> {
        let cmd = decoder.playback(path, fps, size, format)?;
        Self::spawn(cmd, path, fps, size, format, decoder)
    }

    fn spawn(
        mut cmd: std::process::Command,
        path: &Path,
        fps: u32,
        size: (u16, u16),
        format: &'static str,
        decoder: Decoder,
    ) -> Option<Self> {
        let mut child = cmd.stdout(Stdio::piped()).spawn().ok()?;
        let mut stdout = child.stdout.take()?;
        // One frame queued and one being filled. The desktop returns its
        // previous buffer only after the new frame has been presented.
        let (tx, rx) = mpsc::sync_channel(1);
        let (recycle, free) = mpsc::sync_channel(1);
        let player = Self {
            child,
            source: path.to_path_buf(),
            decoder,
            format,
            fps,
            size,
            rx,
            recycle,
            started: false,
            waiting: None,
        };
        std::thread::Builder::new()
            .name("wallpaper-video".into())
            .spawn(move || {
                let bytes = usize::from(size.0) * usize::from(size.1) * 4;
                loop {
                    let mut data = free.try_recv().unwrap_or_else(|_| vec![0; bytes]);
                    if stdout.read_exact(&mut data).is_err()
                        || tx.send(Frame { data, size }).is_err()
                    {
                        break;
                    }
                }
            })
            .ok()?;
        Some(player)
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lock_video_follows_playback_settings_and_respects_opt_out() {
        let mut c = Config::from_toml(
            "[look]\nwallpaper='/tmp/demo.mp4'\nwallpaper_fps=24\nwallpaper_resolution='720p'\nwallpaper_battery=true",
        );
        let live = Live::for_lock(&c).unwrap();
        assert!(live.on_lock_screen && live.pause_battery);
        assert_eq!((live.fps, live.resolution.as_str()), (24, "720p"));
        assert!(!Live::default().on_lock_screen);
        c.wallpaper_lock = false;
        assert!(Live::for_lock(&Config::from_toml(&c.to_toml())).is_none());
        c.wallpaper_lock = true;
        c.wallpaper_play = false;
        assert!(Live::for_lock(&c).is_none());
        c.wallpaper_play = true;
        c.wallpaper_external = true;
        assert!(Live::for_lock(&c).is_none());
        c.wallpaper_external = false;
        for wallpaper in ["space", "/tmp/photo.png", "live:meteor"] {
            c.wallpaper = wallpaper.into();
            assert!(Live::for_lock(&c).is_none());
        }
    }

    #[test]
    fn failed_and_stalled_hardware_fall_back_once_to_software() {
        use std::process::Command;
        let temp = tempfile::tempdir().unwrap();
        let file = temp.path().join("input.mp4");
        let Ok(exit) = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=red:s=64x48:r=10:d=1",
                "-threads",
                "1",
                "-c:v",
                "mpeg4",
            ])
            .arg(&file)
            .status()
        else {
            // FFmpeg is an optional runtime dependency.
            return;
        };
        assert!(exit.success());
        for stalled in [false, true] {
            let mut cmd = Command::new(if stalled { "sleep" } else { "false" });
            if stalled {
                cmd.arg("20");
            }
            let mut player =
                Player::spawn(cmd, &file, 10, (32, 24), "bgra", Decoder::Nvdec).unwrap();
            if stalled {
                player.waiting = Some(Instant::now() - Duration::from_secs(5));
                assert!(matches!(player.next_frame(), Err(TryRecvError::Empty)));
                assert_eq!(player.decoder, Decoder::Nvdec);
                player.waiting = Some(Instant::now() - Player::STARTUP - Duration::from_secs(1));
            }
            let deadline = Instant::now() + Duration::from_secs(8);
            loop {
                match player.next_frame() {
                    Ok(frame) => {
                        assert_eq!(frame.data.len(), 32 * 24 * 4);
                        assert!(frame.data[2] > 200);
                        break;
                    }
                    Err(TryRecvError::Empty) if Instant::now() < deadline => {
                        std::thread::sleep(Duration::from_millis(15))
                    }
                    Err(err) => panic!("missing fallback frame: {err:?}"),
                }
            }
            assert_eq!(player.decoder, Decoder::Cpu);
            assert!(player.started);
            player.child.kill().unwrap();
            player.child.wait().unwrap();
            let id = player.child.id();
            let end = Instant::now() + Duration::from_secs(2);
            loop {
                if matches!(player.next_frame(), Err(TryRecvError::Disconnected)) {
                    break;
                }
                assert!(Instant::now() < end);
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(player.child.id(), id);
        }
    }

    #[test]
    fn frame_size_never_upscales_the_upload() {
        assert_eq!(frame_size(1920, 1200, "720p", false), (1152, 720));
        assert_eq!(frame_size(1920, 1080, "720p", true), (1280, 720));
        assert_eq!(frame_size(1200, 1920, "720p", true), (720, 1152));
        assert_eq!(frame_size(1920, 1200, "2160p", false), (1920, 1200));
        assert_eq!(frame_size(3840, 2160, "screen", false), (3840, 2160));
        assert_eq!(frame_size(1920, 1200, "screen", false), (1920, 1200));
        assert_eq!(frame_size(1920, 1200, "auto", false), (640, 400));
        assert_eq!(frame_size(1920, 1200, "auto", true), (960, 600));
        assert_eq!(frame_size(2160, 3840, "auto", false), (360, 640));
        assert_eq!(frame_size(319, 209, "auto", false), (318, 208));
    }
    #[test]
    fn only_a_visible_playing_scene_needs_frames() {
        let mut l = Live::default();
        let mut config = Config::default();
        l.configure(&config);
        l.reset(vec![(0, 0, 1920, 1200)]);
        l.ready = true;
        let now = Instant::now();
        l.check = Some(now + Duration::from_secs(5));
        for (name, external, overlay) in [
            ("space", false, false),
            ("live:meteor", true, false),
            ("live:lagoon", false, true),
        ] {
            l.tick(name, external, overlay, true, None, now);
            assert!(l.deadline.is_none());
        }
        let name = "live:fireflies";
        let a = l.tick(name, false, false, true, None, now);
        assert!(matches!(a,Change::Regions(rects) if rects.len()>=20));
        assert_eq!(
            l.tick(name, false, false, true, None, now),
            Change::Unchanged
        );
        assert_eq!(l.deadline, Some(now + Duration::from_millis(100)));
        l.covered = true;
        l.tick(name, false, false, true, None, now);
        assert!(l.deadline.is_none());
        l.covered = false;
        let before = l.elapsed;
        assert_eq!(
            l.tick(name, false, false, true, None, now + Duration::from_secs(2)),
            Change::Unchanged
        );
        assert_eq!(l.elapsed, before);
        let now = now + Duration::from_secs(2);
        l.deadline = None;
        l.smooth = true;
        l.battery = true;
        l.tick(name, false, false, true, None, now);
        assert_eq!(l.deadline, Some(now + Duration::from_millis(100)));
        l.fps = 24;
        l.deadline = None;
        l.tick(name, false, false, true, None, now);
        assert_eq!(l.deadline, Some(now + Duration::from_secs_f64(1. / 24.)));
        l.deadline = None;
        l.pause_battery = true;
        l.tick(name, false, false, true, None, now + Duration::from_secs(1));
        assert_eq!(l.deadline, l.check);
        config.wallpaper_play = false;
        l.configure(&config);
        l.tick(name, false, false, true, None, now);
        assert!(l.deadline.is_none());
    }
}
