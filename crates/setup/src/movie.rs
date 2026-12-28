//! Local media for wallpaper playback. Never open playlists, network URLs
//! or device files. The lock screen and other desktops use a still PNG.
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

mod acceleration;
pub use acceleration::Decoder;

pub fn decoder(path: &Path, repeat: bool) -> Option<Command> {
    input(path, repeat, &Decoder::Cpu)
}

fn input(path: &Path, repeat: bool, decoder: &Decoder) -> Option<Command> {
    if !path.is_absolute() || !path.is_file() {
        return None;
    }
    let movie = mimshel_core::wallpaper::video(path.to_str()?);
    if !movie && (repeat || !path.extension()?.eq_ignore_ascii_case("webp")) {
        return None;
    }
    let mut cmd = Command::new("ffmpeg");
    // The guard's small mmap threshold is intended for the shell. In FFmpeg
    // it forces repeated large buffer mappings during GPU frame transfers.
    // Keep any allocator settings supplied by the user.
    mimshel_apps::launch::without_service_env(&mut cmd);
    cmd.stdin(Stdio::null()).stderr(Stdio::null()).args([
        "-nostdin",
        "-hide_banner",
        "-loglevel",
        "error",
        "-filter_threads",
        "1",
        "-threads",
        "1",
        "-protocol_whitelist",
        "file",
        "-format_whitelist",
        if movie {
            "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm"
        } else {
            "webp_pipe"
        },
    ]);
    if repeat {
        cmd.args(["-stream_loop", "-1"]);
    }
    decoder.input_options(&mut cmd);
    cmd.arg("-i")
        .arg(path)
        .args(["-map", "0:V:0", "-an", "-sn", "-dn", "-threads", "1"]);
    Some(cmd)
}

// Cancellation and timeout are handled on the worker that owns the child.
// Never return with a decoder still writing into the temporary file.
fn wait_frame(mut child: std::process::Child, cancel: &AtomicBool) -> Option<()> {
    let end = Instant::now() + Duration::from_secs(8);
    while !cancel.load(Ordering::Relaxed) && Instant::now() < end {
        match child.try_wait() {
            Ok(Some(exit)) => return exit.success().then_some(()),
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(_) => break,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}

/// Decode exactly one cover-sized RGBA frame. The anonymous output lets
/// the worker poll for cancellation without ever blocking on a full pipe.
pub fn thumbnail(
    path: &Path,
    width: u32,
    height: u32,
    cancel: &AtomicBool,
) -> Option<tiny_skia::Pixmap> {
    use std::io::{Read, Seek};
    if cancel.load(Ordering::Relaxed) || width.checked_mul(height)? > 4096 * 4096 {
        return None;
    }
    let mut image = tiny_skia::Pixmap::new(width, height)?;
    let mut out = tempfile::tempfile().ok()?;
    let filter = format!(
        "crop=w='min(iw,ih*{width}/{height})':h='min(ih,iw*{height}/{width})':exact=1,scale={width}:{height}"
    );
    let child = decoder(path, false)?
        .args([
            "-frames:v",
            "1",
            "-vf",
            &filter,
            "-pix_fmt",
            "rgba",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdout(out.try_clone().ok()?)
        .spawn()
        .ok()?;
    wait_frame(child, cancel)?;
    out.rewind().ok()?;
    out.read_exact(image.data_mut()).ok()?;
    // tiny-skia stores premultiplied RGBA. WebP can have transparent pixels.
    for px in image.data_mut().as_chunks_mut::<4>().0 {
        let alpha = u16::from(px[3]);
        if alpha != 255 {
            for c in &mut px[..3] {
                *c = ((u16::from(*c) * alpha + 127) / 255) as u8;
            }
        }
    }
    Some(image)
}

pub fn poster(path: &Path) -> Option<PathBuf> {
    let mut cmd = decoder(path, false)?;
    let meta = path.metadata().ok()?;
    let mut key = Sha256::new();
    key.update(path.as_os_str().as_encoded_bytes());
    key.update(meta.len().to_le_bytes());
    key.update(
        meta.modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_nanos()
            .to_le_bytes(),
    );
    let dir =
        mimshel_core::names::dir_in(&crate::sys::home().join(".local/share")).join("wallpapers");
    let file = dir.join(format!("poster-{:x}.png", key.finalize()));
    if file
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() > 0)
    {
        return Some(file);
    }
    std::fs::create_dir_all(&dir).ok()?;
    let tmp = tempfile::NamedTempFile::new_in(&dir).ok()?;
    let output = tmp.reopen().ok()?;
    let child = cmd
        .args([
            "-frames:v",
            "1",
            "-vf",
            "scale=w='min(1920,iw)':h='min(1200,ih)':force_original_aspect_ratio=decrease",
            "-c:v",
            "png",
            "-f",
            "image2pipe",
            "pipe:1",
        ])
        .stdout(output)
        .spawn()
        .ok()?;
    wait_frame(child, &AtomicBool::new(false))?;
    if tmp.as_file().metadata().ok()?.len() == 0 {
        return None;
    }
    tmp.persist(&file).ok()?;
    Some(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decoder_only_accepts_local_media_files() {
        for name in [
            "https://example.org/a.mp4",
            "/dev/null",
            "test.mov",
            "/etc/passwd",
        ] {
            assert!(decoder(Path::new(name), true).is_none());
        }
    }
}
