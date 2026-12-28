//! Wallpaper choices shared by both pickers, the CLI and the desktop.
use crate::config::{Config, set_value, setting_value};
use crate::i18n::{Language, t};
use std::path::Path;
use toml_edit::Value;

pub const PICTURES: [&str; 3] = ["space", "waves", "aurora"];
pub const SCENES: [&str; 3] = ["live:meteor", "live:lagoon", "live:fireflies"];

pub const RESOLUTIONS: [&str; 9] = [
    "auto", "360p", "480p", "540p", "720p", "1080p", "1440p", "2160p", "screen",
];
pub const DECODERS: [&str; 4] = ["auto", "vaapi", "nvdec", "cpu"];
pub const FRAME_RATES: [u32; 11] = [0, 5, 10, 15, 20, 24, 25, 30, 48, 50, 60];

pub fn rate(requested: u32, smooth: bool, battery: bool) -> u32 {
    if (1..=60).contains(&requested) {
        requested
    } else if smooth && !battery {
        20
    } else {
        10
    }
}

pub fn video(value: &str) -> bool {
    let path = Path::new(value);
    path.is_absolute() && extension(path, &["mp4", "webm", "mkv", "mov", "m4v"])
}

fn extension(path: &Path, choices: &[&str]) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| choices.iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

pub fn supported(path: &Path) -> bool {
    path.is_absolute()
        && path
            .to_str()
            .is_some_and(|s| video(s) || extension(path, &["png", "jpg", "jpeg", "webp", "svg"]))
}

pub fn live(value: &str) -> bool {
    SCENES.contains(&value) || video(value)
}

pub fn label(lang: Language, value: &str) -> String {
    let key = match value {
        "space" => "wallpaper.space",
        "waves" => "wallpaper.waves",
        "aurora" => "wallpaper.aurora",
        "live:meteor" => "wallpaper.meteor",
        "live:lagoon" => "wallpaper.lagoon",
        "live:fireflies" => "wallpaper.fireflies",
        _ => {
            return Path::new(value)
                .file_name()
                .and_then(|p| p.to_str())
                .unwrap_or(t(lang, "wallpaper.custom"))
                .to_string();
        }
    };
    t(lang, key).into()
}

pub fn gallery(current: &str, picture: &str, movie: &str) -> Vec<String> {
    let mut list = Vec::new();
    for (builtins, custom, is_movie) in [(SCENES, movie, true), (PICTURES, picture, false)] {
        list.extend(builtins.map(str::to_owned));
        let current_file = supported(Path::new(current)) && video(current) == is_movie;
        let path = if current_file { current } else { custom };
        if supported(Path::new(path)) && video(path) == is_movie {
            list.push(path.to_owned());
        }
    }
    list
}

/// Keep the last local picture and video available when switching categories.
/// A deliberate choice takes precedence over an existing external desktop.
pub fn select(text: &str, value: &str) -> Option<String> {
    let before = Config::from_toml(text);
    let mut out = set_value(
        text,
        "look",
        "wallpaper",
        setting_value("look.wallpaper", value).ok()?,
    )?;
    for path in [before.wallpaper.as_str(), value] {
        if supported(Path::new(path)) {
            let key = if video(path) {
                "wallpaper_video"
            } else {
                "wallpaper_picture"
            };
            out = set_value(&out, "look", key, Value::from(path))?;
        }
    }
    out = set_value(&out, "look", "wallpaper_external", Value::from(false))?;
    if live(value) {
        out = set_value(&out, "look", "wallpaper_play", Value::from(true))?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn playback_settings_roundtrip_and_legacy_automatic_modes() {
        use crate::config::toml_error;
        for decoder in DECODERS {
            let text = format!("[look]\nwallpaper_decoder='{decoder}'\n");
            assert!(toml_error(&text).is_none());
            let cfg = Config::from_toml(&Config::from_toml(&text).to_toml());
            assert_eq!(cfg.wallpaper_decoder, decoder);
        }
        assert!(setting_value("look.wallpaper_decoder", "untrusted").is_err());
        for size in RESOLUTIONS {
            for fps in [0, 5, 24, 60] {
                let text = format!("[look]\nwallpaper_resolution='{size}'\nwallpaper_fps={fps}\n");
                assert!(toml_error(&text).is_none());
                let cfg = Config::from_toml(&Config::from_toml(&text).to_toml());
                assert_eq!(cfg.wallpaper_resolution, size);
                assert_eq!(cfg.wallpaper_fps, fps);
            }
        }
        for bad in [
            "wallpaper_resolution='8K'",
            "wallpaper_resolution=720",
            "wallpaper_decoder=123",
            "wallpaper_decoder='unknown'",
            "wallpaper_fps=-1",
            "wallpaper_fps=99",
            "wallpaper_fps='10'",
        ] {
            let text = format!("[look]\n{bad}\n");
            assert!(toml_error(&text).is_some());
            let cfg = Config::from_toml(&text);
            assert_eq!(cfg.wallpaper_fps, 0);
            assert_eq!(cfg.wallpaper_decoder, "auto");
            assert_eq!(cfg.wallpaper_resolution, "auto");
        }
        let old = Config::from_toml("[look]\nwallpaper_smooth=true");
        assert_eq!(rate(old.wallpaper_fps, old.wallpaper_smooth, false), 20);
        assert_eq!(rate(old.wallpaper_fps, old.wallpaper_smooth, true), 10);
        assert_eq!(rate(24, true, true), 24);
        assert!(setting_value("look.wallpaper_resolution", "720p").is_ok());
        assert!(setting_value("look.wallpaper_fps", "61").is_err());
    }
    #[test]
    fn old_files_preserve_external_desktops_and_both_pickers_remember_local_files() {
        let old = "[look]\nwallpaper = '/tmp/Лес.JPG' # mine\n";
        assert!(Config::from_toml(old).wallpaper_external);
        let text = select(old, "/tmp/Sea.MP4").unwrap();
        let text = select(&text, SCENES[2]).unwrap();
        assert!(text.contains("# mine"));
        let c = Config::from_toml(&text);
        assert!(!c.wallpaper_external && c.wallpaper_play);
        let list = gallery(&c.wallpaper, &c.wallpaper_picture, &c.wallpaper_video);
        assert_eq!(list.len(), 8);
        assert_eq!(list[3], "/tmp/Sea.MP4");
        assert_eq!(list[7], "/tmp/Лес.JPG");
        assert_eq!(Config::from_toml(&c.to_toml()), c);
        assert!(!video("https://example.org/sea.mp4"));
        assert!(!supported(Path::new("/tmp/docs.pdf")));
    }
}
