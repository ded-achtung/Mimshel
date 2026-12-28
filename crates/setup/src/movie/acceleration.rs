//! Select a real device once per player. FFmpeg tests the actual codec and
//! driver by producing a hardware frame. No GPU is opened during discovery.
use std::fs;
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};
use std::process::Command;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Decoder {
    Vaapi(PathBuf),
    Nvdec,
    Cpu,
}

fn render_node() -> Option<PathBuf> {
    // Hybrid laptops can expose an NVIDIA DRM node next to the integrated GPU.
    // Avoid probing the discrete device through the VA-API translation layer.
    let mut nodes = Vec::new();
    for entry in fs::read_dir("/dev/dri").ok()?.flatten() {
        let name = entry.file_name();
        if !name
            .to_str()
            .and_then(|n| n.strip_prefix("renderD"))
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            // On a bind-mounted GPU the directory entry can still describe
            // the regular mount point. Check the actual node, without following links.
            || !fs::symlink_metadata(entry.path()).is_ok_and(|m| m.file_type().is_char_device())
        {
            continue;
        }
        let device = Path::new("/sys/class/drm").join(&name).join("device");
        let vendor = fs::read_to_string(device.join("vendor")).unwrap_or_default();
        if vendor.trim() == "0x10de" {
            continue;
        }
        let primary = fs::read_to_string(device.join("boot_vga")).is_ok_and(|v| v.trim() == "1");
        nodes.push((!primary, entry.path()));
    }
    nodes.into_iter().min().map(|(_, path)| path)
}

impl Decoder {
    pub fn select(preference: &str, battery: bool) -> Self {
        if preference == "cpu" {
            return Self::Cpu;
        }
        let vaapi = if preference == "nvdec" {
            None
        } else {
            render_node()
        };
        let nvidia = Path::new("/dev/nvidiactl").exists() && Path::new("/dev/nvidia0").exists();
        Self::choose(preference, battery, vaapi, nvidia)
    }

    fn choose(preference: &str, battery: bool, vaapi: Option<PathBuf>, nvidia: bool) -> Self {
        match (preference, vaapi) {
            ("auto" | "vaapi", Some(node)) => Self::Vaapi(node),
            ("nvdec", _) if nvidia => Self::Nvdec,
            ("auto", None) if nvidia && !battery => Self::Nvdec,
            _ => Self::Cpu,
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Vaapi(_) => "vaapi",
            Self::Nvdec => "nvdec",
        }
    }

    pub(super) fn input_options(&self, cmd: &mut Command) {
        match self {
            Self::Vaapi(node) => {
                cmd.args([
                    "-hwaccel",
                    "vaapi",
                    "-hwaccel_output_format",
                    "vaapi",
                    "-hwaccel_device",
                ])
                .arg(node);
            }
            Self::Nvdec => {
                cmd.args(["-hwaccel", "cuda", "-hwaccel_output_format", "cuda"]);
            }
            Self::Cpu => {}
        }
    }

    /// Keep full-resolution frames on the device. Only download the resized
    /// NV12 image before the final CPU conversion for X11 or the preview.
    pub fn playback(
        &self,
        path: &Path,
        fps: u32,
        (w, h): (u16, u16),
        pixel_format: &str,
    ) -> Option<Command> {
        let mut cmd = super::input(path, true, self)?;
        let scale = match self {
            Self::Cpu => {
                format!("scale={w}:{h}:force_original_aspect_ratio=increase:flags=fast_bilinear")
            }
            gpu => {
                let (filter, options) = match gpu {
                    Self::Vaapi(_) => ("scale_vaapi", "mode=fast"),
                    _ => ("scale_cuda", "interp_algo=bilinear"),
                };
                format!(
                    "{filter}=w={w}:h={h}:force_original_aspect_ratio=increase:force_divisible_by=2:format=nv12:{options},hwdownload,format=nv12"
                )
            }
        };
        let vf = format!("fps={fps},{scale},crop={w}:{h},setsar=1");
        cmd.args([
            "-vf",
            &vf,
            "-pix_fmt",
            pixel_format,
            "-f",
            "rawvideo",
            "pipe:1",
        ]);
        Some(cmd)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prefer_integrated_and_do_not_wake_nvidia_on_battery() {
        let node = PathBuf::from("/dev/dri/renderD129");
        let both = |choice, battery| Decoder::choose(choice, battery, Some(node.clone()), true);
        assert_eq!(both("auto", false), Decoder::Vaapi(node.clone()));
        assert_eq!(both("auto", true), Decoder::Vaapi(node.clone()));
        assert_eq!(both("vaapi", false), Decoder::Vaapi(node.clone()));
        assert_eq!(both("nvdec", true), Decoder::Nvdec);
        assert_eq!(both("cpu", false), Decoder::Cpu);
        assert_eq!(Decoder::choose("auto", true, None, true), Decoder::Cpu);
        assert_eq!(Decoder::choose("auto", false, None, true), Decoder::Nvdec);
        assert_eq!(
            Decoder::choose("nvdec", false, Some(node), false),
            Decoder::Cpu
        );
        assert_eq!(Decoder::choose("vaapi", false, None, true), Decoder::Cpu);
    }
    #[test]
    fn device_before_input_download_after_resize_and_local_files_only() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("test video.mp4");
        fs::write(&file, b"test").unwrap();
        for (device, accel, scale) in [
            (
                Decoder::Vaapi("/dev/dri/renderD129".into()),
                "vaapi",
                "scale_vaapi",
            ),
            (Decoder::Nvdec, "cuda", "scale_cuda"),
        ] {
            let cmd = device.playback(&file, 24, (1152, 720), "bgra").unwrap();
            let args = cmd
                .get_args()
                .map(|a| a.to_str().unwrap())
                .collect::<Vec<_>>();
            let index = |key| args.iter().position(|v| *v == key).unwrap();
            assert!(index("-hwaccel") < index("-i"));
            assert_eq!(args[index("-hwaccel_output_format") + 1], accel);
            assert_eq!(args[index("-protocol_whitelist") + 1], "file");
            assert_eq!(args[index("-i") + 1], file.to_str().unwrap());
            let vf = args[index("-vf") + 1];
            assert!(vf.starts_with(&format!("fps=24,{scale}=w=1152:h=720:")));
            assert!(vf.ends_with(",hwdownload,format=nv12,crop=1152:720,setsar=1"));
            assert!(
                device
                    .playback(
                        Path::new("https://example.org/a.mp4"),
                        10,
                        (640, 360),
                        "rgba"
                    )
                    .is_none()
            );
        }
    }
}
