//! Build a bounded playback copy off the UI thread after a manual quality
//! change. The original remains playable during encoding and on any failure.
use crate::movie::decoder;
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Seek};
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};

const LIMIT: u64 = 256 * 1024 * 1024;

pub struct Preparation {
    cancel: Arc<AtomicBool>,
    worker: Option<std::thread::JoinHandle<Option<String>>>,
}

impl Preparation {
    pub fn start(source: &str, size: (u16, u16), fps: u32, encode: bool) -> Self {
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let path = PathBuf::from(source);
        let worker = std::thread::Builder::new()
            .name("wallpaper-copy".into())
            .spawn(move || {
                let root = std::env::var_os("XDG_CACHE_HOME")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
                    .unwrap_or_else(|| crate::sys::home().join(".cache"));
                let dir = root
                    .join(mimshel_core::names::APP)
                    .join("wallpaper-playback");
                prepare(&dir, &path, size, fps, encode, &flag)?
                    .into_os_string()
                    .into_string()
                    .ok()
            })
            .ok();
        Self { cancel, worker }
    }

    pub fn running(&self) -> bool {
        self.worker.as_ref().is_some_and(|job| !job.is_finished())
    }

    pub fn ready(&mut self) -> Option<String> {
        if self.running() {
            return None;
        }
        self.worker.take()?.join().ok()?
    }
}

impl Drop for Preparation {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn identity(path: &Path, size: (u16, u16), fps: u32) -> Option<String> {
    let m = path.metadata().ok()?;
    if !m.is_file() {
        return None;
    }
    let mut digest = Sha256::new();
    digest.update(path.as_os_str().as_encoded_bytes());
    for x in [
        m.dev(),
        m.ino(),
        m.len(),
        m.mtime() as u64,
        m.mtime_nsec() as u64,
    ] {
        digest.update(x.to_le_bytes());
    }
    digest.update(size.0.to_le_bytes());
    digest.update(size.1.to_le_bytes());
    digest.update(fps.to_le_bytes());
    Some(format!("play-{:x}.mp4", digest.finalize()))
}

fn run(cmd: &mut Command, limit: u64, cancel: &AtomicBool) -> Option<()> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stop = Instant::now() + Duration::from_secs(limit);
    loop {
        match child.try_wait() {
            Ok(Some(exit)) => return exit.success().then_some(()),
            Ok(None) if !cancel.load(Ordering::Relaxed) && Instant::now() < stop => {
                std::thread::sleep(Duration::from_millis(40))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

struct Info {
    width: u32,
    height: u32,
    rate: f64,
    duration: f64,
}

fn probe(path: &Path, cancel: &AtomicBool) -> Option<Info> {
    let mut file = tempfile::tempfile().ok()?;
    let mut cmd = Command::new("ffprobe");
    cmd.args([
        "-v",
        "error",
        "-protocol_whitelist",
        "file",
        "-format_whitelist",
        "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm",
        "-select_streams",
        "V:0",
        "-show_entries",
        "stream=width,height,avg_frame_rate:format=duration",
        "-of",
        "default=nw=1",
    ])
    .arg(path)
    .stdout(file.try_clone().ok()?);
    run(&mut cmd, 8, cancel)?;
    file.rewind().ok()?;
    let mut text = String::new();
    file.take(4096).read_to_string(&mut text).ok()?;
    let get = |key: &str| text.lines().find_map(|s| s.strip_prefix(key));
    let (a, b) = get("avg_frame_rate=")?.split_once('/')?;
    let rate = a.parse::<f64>().ok()? / b.parse::<f64>().ok()?;
    let duration = get("duration=")?.parse::<f64>().ok()?;
    if !duration.is_finite() || duration <= 0. || !rate.is_finite() || rate <= 0. {
        return None;
    }
    Some(Info {
        width: get("width=")?.parse().ok()?,
        height: get("height=")?.parse().ok()?,
        rate,
        duration,
    })
}

fn prepare(
    dir: &Path,
    path: &Path,
    size: (u16, u16),
    fps: u32,
    encode: bool,
    cancel: &AtomicBool,
) -> Option<PathBuf> {
    let key = identity(path, size, fps)?;
    let dest = dir.join(&key);
    if dest
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() > 0 && m.len() < LIMIT)
    {
        return Some(dest);
    }
    if !encode {
        return None;
    }
    // A user often changes both menus in succession.
    for _ in 0..30 {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let input = probe(path, cancel)?;
    let (w, h) = size;
    let downscale = input.width > u32::from(w) && input.height > u32::from(h);
    let reduce = input.rate > f64::from(fps) + 0.01;
    if !downscale && !reduce {
        return None;
    }
    let mut filters = Vec::new();
    if reduce {
        filters.push(format!("fps={fps}"));
    }
    if downscale {
        filters.push(format!(
            "scale={w}:{h}:force_original_aspect_ratio=increase:flags=bicubic,crop={w}:{h},setsar=1"
        ));
    } else {
        filters.push("scale=trunc(iw/2)*2:trunc(ih/2)*2".into());
    }
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
        .ok()?;
    if dir.symlink_metadata().ok()?.is_symlink() {
        return None;
    }
    let temp = tempfile::Builder::new()
        .prefix(".building-")
        .suffix(".mp4")
        .tempfile_in(dir)
        .ok()?;
    let mut cmd = decoder(path, false)?;
    cmd.args([
        "-vf",
        &filters.join(","),
        "-map_metadata",
        "-1",
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-crf",
        "20",
        "-pix_fmt",
        "yuv420p",
        "-threads",
        "1",
        "-fs",
        &LIMIT.to_string(),
        "-y",
    ])
    .arg(temp.path())
    .stdout(Stdio::null());
    run(&mut cmd, 180, cancel)?;
    if temp.as_file().metadata().ok()?.len() >= LIMIT {
        return None;
    }
    let result = probe(temp.path(), cancel)?;
    if (result.duration - input.duration).abs() > 1.0 + 1.0 / f64::from(fps)
        || cancel.load(Ordering::Relaxed)
        || identity(path, size, fps)? != key
    {
        return None;
    }
    temp.persist(&dest).ok()?;
    // Only prune our own generated names, never the originals or an import.
    if let Ok(files) = dir.read_dir() {
        for file in files.flatten() {
            if let Some(id) = file
                .file_name()
                .to_str()
                .and_then(|s| s.strip_prefix("play-"))
                .and_then(|s| s.strip_suffix(".mp4"))
                && id.len() == 64
                && id.bytes().all(|b| b.is_ascii_hexdigit())
                && file.path() != dest
                && file.file_type().is_ok_and(|t| t.is_file())
            {
                let _ = fs::remove_file(file.path());
            }
        }
    }
    Some(dest)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn profile_or_input_changes_do_not_reuse_a_different_copy() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("movie.mp4");
        fs::write(&src, b"original").unwrap();
        let size = (1280, 720);
        let output = dir.path().join(identity(&src, size, 10).unwrap());
        fs::write(&output, b"ready").unwrap();
        let check =
            |size, fps| prepare(dir.path(), &src, size, fps, false, &AtomicBool::new(false));
        assert_eq!(check(size, 10), Some(output));
        assert!(check(size, 20).is_none());
        assert!(check((640, 360), 10).is_none());
        fs::write(&src, b"replaced video").unwrap();
        assert!(check(size, 10).is_none());
        assert!(prepare(dir.path(), &src, size, 10, true, &AtomicBool::new(true)).is_none());
    }
}
