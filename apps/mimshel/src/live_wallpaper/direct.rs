//! Native VA-API playback. The desktop receives frame notifications and
//! checks the player's progress. No decoded images pass through the daemon.
use crate::platform::{Background, MovieLayer};
use mimshel_core::wallpaper;
use mimshel_setup::movie::Decoder;
use std::io::{ErrorKind, Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

pub(super) struct Direct {
    pub size: (u16, u16),
    pub fps: u32,
    pub started: bool,
    pub playing: bool,
    pub layer: MovieLayer,
    child: Child,
    control: UnixStream,
    progress: Instant,
    pub damage: Instant,
}

impl Direct {
    pub fn start(
        desktop: &Background,
        name: &str,
        decoder: &Decoder,
        size: (u16, u16),
        fps: u32,
    ) -> Option<Box<Self>> {
        let Decoder::Vaapi(device) = decoder else {
            return None;
        };
        if !wallpaper::video(name)
            || !Path::new(name).is_file()
            || mimshel_core::names::flag("NO_DIRECT_VIDEO")
        {
            return None;
        }
        let layer = desktop.movie_layer(size)?;
        let (control, worker) = UnixStream::pair().ok()?;
        control.set_nonblocking(true).ok()?;
        // Python only binds the optional system GStreamer plugins. The
        // actual frame path stays inside VA, DMA-BUF and the GL sink.
        let mut cmd = Command::new("/usr/bin/python3");
        mimshel_apps::launch::without_service_env(&mut cmd);
        cmd.args(["-I", "-c", include_str!("vaapi.py")])
            .arg(name)
            .arg(device)
            .arg(layer.id().to_string())
            .arg(size.0.to_string())
            .arg(size.1.to_string())
            .arg(fps.to_string())
            .env("GST_GL_PLATFORM", "egl")
            .env("GST_GL_WINDOW", "x11")
            .env("GST_GL_API", "gles2")
            .stdin(Stdio::from(OwnedFd::from(worker)))
            .stdout(Stdio::null());
        if !mimshel_core::names::flag("TIMING") {
            cmd.stderr(Stdio::null());
        }
        let child = cmd.spawn().ok()?;
        let now = Instant::now();
        Some(Box::new(Self {
            size,
            fps,
            started: false,
            playing: true,
            layer,
            control,
            child,
            progress: now,
            damage: now,
        }))
    }

    /// The worker sends a heartbeat only after the video sink has presented
    /// another frame. Keep the opaque poster until the first confirmation.
    pub fn poll(&mut self, play: bool, now: Instant) -> bool {
        if self.child.try_wait().ok() != Some(None) {
            return false;
        }
        if self.playing != play {
            if self
                .control
                .write_all(if play { b"1" } else { b"0" })
                .is_err()
            {
                return false;
            }
            self.playing = play;
            self.damage = now;
            self.progress = now;
        }
        match heartbeat(&mut self.control) {
            Some(true) => {
                self.progress = now;
                if !self.started {
                    self.started = true;
                    self.damage = now;
                }
            }
            Some(false) => {}
            None => return false,
        }
        // A running sink alone cannot prove that the window system is
        // forwarding the frames. Fall back if either side stops advancing.
        !play
            || now.saturating_duration_since(self.progress.min(self.damage))
                < Duration::from_secs(4)
    }
}

fn heartbeat(control: &mut UnixStream) -> Option<bool> {
    let mut bytes = [0; 64];
    match control.read(&mut bytes) {
        Ok(0) => None,
        Ok(n) => bytes[..n].iter().all(|&b| b == b'+').then_some(true),
        Err(e) if e.kind() == ErrorKind::WouldBlock => Some(false),
        Err(_) => None,
    }
}

impl Drop for Direct {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_rendered_frame_reveals_the_video_layer() {
        let (mut shell, mut worker) = UnixStream::pair().unwrap();
        shell.set_nonblocking(true).unwrap();
        assert_eq!(heartbeat(&mut shell), Some(false));
        worker.write_all(b"++").unwrap();
        assert_eq!(heartbeat(&mut shell), Some(true));
        worker.write_all(b"?").unwrap();
        assert_eq!(heartbeat(&mut shell), None);
        drop(worker);
        assert_eq!(heartbeat(&mut shell), None);
    }
}
