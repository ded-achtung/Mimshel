//! Network I/O is confined to the on-demand catalog. Only the API
//! sees the user's key. Images and the selected video use anonymous requests.
use mimshel_core::{i18n::Language, uri::percent_encode};
use mimshel_core::{i18n::t, wallpaper};
use mimshel_settings::view::catalog::{CardInfo, PER_PAGE};
use serde_json::Value;
use std::fs::{self, File};
use std::io::{Read, Seek, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use tempfile::NamedTempFile;
use zeroize::Zeroizing;

pub type Result<T> = std::result::Result<T, &'static str>;
const API: &str = "https://api.pexels.com/v1/videos/search?";
pub const NETWORK: &str = "catalog.network";
pub const STORAGE: &str = "catalog.storage";
const AUTH: &str = "pexels.auth";
pub const MIB: u64 = 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Media {
    Local(String),
    Download {
        id: u64,
        url: String,
        extension: &'static str,
    },
    Loop {
        id: String,
        sample: String,
    },
}

#[derive(Clone, Debug)]
pub struct Clip {
    pub title: String,
    pub source: &'static str,
    pub credit: String,
    pub page: Option<String>,
    pub height: u64,
    pub duration: u64,
    pub picture: Option<String>,
    pub media: Media,
}

impl Clip {
    pub fn card(&self, lang: Language) -> CardInfo {
        let local = matches!(self.media, Media::Local(_));
        let account = matches!(self.media, Media::Loop { .. });
        let saved = local || super::library::saved(self, lang).is_some();
        let live = match &self.media {
            Media::Local(path) => wallpaper::live(path),
            _ => true,
        };
        let source = if local {
            self.source.to_string()
        } else if self.credit.is_empty() {
            format!("{} ↗", self.source)
        } else {
            format!("{} ↗ · {}", self.source, self.credit)
        };
        let detail = match &self.media {
            Media::Local(path) if path.starts_with('/') => t(lang, "catalog.saved").into(),
            Media::Local(_) => String::new(),
            _ if saved => t(lang, "catalog.saved").into(),
            _ if self.duration == 0 => format!("{}p", self.height),
            _ => format!(
                "{}p · {}:{:02}",
                self.height,
                self.duration / 60,
                self.duration % 60
            ),
        };
        CardInfo {
            title: self.title.clone(),
            source,
            live,
            account,
            saved,
            link: self.page.is_some(),
            detail,
            image: None,
        }
    }
}

pub struct Page {
    pub clips: Vec<Clip>,
    pub next: bool,
}

fn locale(lang: Language) -> &'static str {
    match lang.resolve() {
        Language::Ru => "ru-RU",
        Language::Zh => "zh-CN",
        Language::ZhTw => "zh-TW",
        _ => "en-US",
    }
}

pub fn encode(query: &str) -> String {
    percent_encode(query.trim())
        .replace('/', "%2F")
        .replace('.', "%2E")
}

pub fn website(lang: Language, query: &str) -> String {
    let dir = match locale(lang) {
        "en-US" => String::new(),
        other => format!("{}/", other.to_ascii_lowercase()),
    };
    format!(
        "https://www.pexels.com/{dir}search/videos/{}/",
        encode(query)
    )
}

fn api_url(lang: Language, query: &str, page: u32) -> String {
    format!(
        "{API}query={}&locale={}&orientation=landscape&per_page={PER_PAGE}&page={page}",
        encode(query),
        locale(lang)
    )
}

fn directory(xdg: &str, fallback: &str) -> Result<PathBuf> {
    let root = std::env::var_os(xdg)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(fallback))
        })
        .ok_or(STORAGE)?;
    Ok(root.join(mimshel_core::names::APP))
}

pub fn key_path() -> Result<PathBuf> {
    Ok(directory("XDG_CONFIG_HOME", ".config")?.join("pexels.key"))
}

pub fn loop_key_path() -> Result<PathBuf> {
    Ok(directory("XDG_CONFIG_HOME", ".config")?.join("infinitylooper.key"))
}

pub fn valid_loop_id(id: &str) -> bool {
    id.starts_with("IL-")
        && (5..=64).contains(&id.len())
        && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

pub fn valid_key(key: &str) -> bool {
    (1..=256).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_graphic())
}

pub fn load_key(path: &Path) -> Result<Zeroizing<String>> {
    use rustix::fs::{Mode, OFlags, open};
    let fd = open(
        path,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
        Mode::empty(),
    )
    .map_err(|_| AUTH)?;
    let file = File::from(fd);
    let meta = file.metadata().map_err(|_| AUTH)?;
    if !meta.is_file()
        || meta.mode() & 0o077 != 0
        || meta.uid() != rustix::process::getuid().as_raw()
        || meta.len() > 258
    {
        return Err(AUTH);
    }
    let mut key = Zeroizing::new(String::with_capacity(259));
    file.take(259).read_to_string(&mut key).map_err(|_| AUTH)?;
    valid_key(key.trim()).then_some(key).ok_or(AUTH)
}

pub fn save_key(path: &Path, key: &str) -> Result<()> {
    if !valid_key(key) {
        return Err(AUTH);
    }
    let dir = path.parent().ok_or(STORAGE)?;
    fs::create_dir_all(dir).map_err(|_| STORAGE)?;
    let mut tmp = NamedTempFile::new_in(dir).map_err(|_| STORAGE)?;
    tmp.write_all(key.as_bytes()).map_err(|_| STORAGE)?;
    tmp.persist(path).map_err(|_| STORAGE)?;
    Ok(())
}

fn clip(v: &Value) -> Option<Clip> {
    let id = v["id"].as_u64()?;
    let author: String = v["user"]["name"]
        .as_str()?
        .chars()
        .filter(|c| !c.is_control())
        .take(100)
        .collect();
    let (height, link) = v["video_files"]
        .as_array()?
        .iter()
        .filter_map(|file| {
            let link = file["link"].as_str()?;
            let (w, h) = (file["width"].as_u64()?, file["height"].as_u64()?);
            (file["file_type"] == "video/mp4"
                && w > h
                && (1..=1080).contains(&h)
                && w <= 2560
                && (link.starts_with("https://videos.pexels.com/")
                    || link.starts_with("https://player.vimeo.com/external/")))
            .then_some((h, link))
        })
        .min_by_key(|(h, _)| (h.abs_diff(720), *h))?;
    let picture = v["image"]
        .as_str()
        .filter(|s| s.starts_with("https://images.pexels.com/"))
        .map(|s| {
            format!(
                "{}?fit=crop&w=480&h=270&auto=compress&fm=jpg",
                s.split('?').next().unwrap_or(s)
            )
        });
    Some(Clip {
        title: author,
        source: "Pexels",
        credit: String::new(),
        page: Some(format!("https://www.pexels.com/video/{id}/")),
        picture,
        media: Media::Download {
            id,
            url: link.into(),
            extension: "mp4",
        },
        height,
        duration: v["duration"].as_u64().unwrap_or_default(),
    })
}

fn parse(data: &[u8]) -> Result<Page> {
    let result: Value = serde_json::from_slice(data).map_err(|_| NETWORK)?;
    let videos = result["videos"].as_array().ok_or(NETWORK)?;
    Ok(Page {
        clips: videos.iter().take(PER_PAGE).filter_map(clip).collect(),
        // Never follow a server-supplied URL with the Authorization header.
        next: result["next_page"].as_str().is_some_and(|s| !s.is_empty()),
    })
}

/// Stream to a private file. The API token enters curl via stdin, never
/// through the URL, process arguments, logs or the shell's main config.
fn get(url: &str, key: Option<&str>, file: &File, max: u64, cancel: &AtomicBool) -> Result<()> {
    transfer(Request::Get(url, key), file, max, cancel)
}

enum Request<'a> {
    Get(&'a str, Option<&'a str>),
    Account(&'a str, Option<&'a str>),
    Signed(&'a str),
}

fn transfer(req: Request<'_>, file: &File, max: u64, cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Ordering::Relaxed) {
        return Err(NETWORK);
    }
    let mut cmd = Command::new("curl");
    cmd.args([
        "-q",
        "--silent",
        "--globoff",
        "--proto",
        "=https",
        "--user-agent",
        concat!(
            "Mimshel/",
            env!("CARGO_PKG_VERSION"),
            " (https://github.com/ded-achtung/Mimshel)"
        ),
        "--connect-timeout",
        "6",
        "--max-time",
        if max > MIB { "120" } else { "12" },
        "--max-filesize",
    ])
    .arg(max.to_string())
    .args(["--write-out", "%{stderr}%{http_code}"])
    .stdout(file.try_clone().map_err(|_| STORAGE)?)
    .stderr(Stdio::piped());
    let mut private = Zeroizing::new(String::new());
    let mut auth_error = None;
    match req {
        Request::Get(url, key) => {
            cmd.args(["--url", url]);
            if let Some(key) = key {
                if !url.starts_with(API) || !valid_key(key) {
                    return Err(AUTH);
                }
                auth_error = Some(AUTH);
                cmd.args(["--header", "@-"]);
                private.push_str("Authorization: ");
                private.push_str(key);
            } else if url.starts_with("https://videos.pexels.com/")
                || url.starts_with("https://player.vimeo.com/external/")
            {
                cmd.args(["--location", "--max-redirs", "3", "--proto-redir", "=https"]);
            }
        }
        Request::Account(key, id) => {
            if !valid_key(key) {
                return Err("catalog.loop_auth");
            }
            auth_error = Some("catalog.loop_auth");
            cmd.args(["--header", "@-"]);
            private.push_str("Authorization: Bearer ");
            private.push_str(key);
            if let Some(id) = id {
                if !valid_loop_id(id) {
                    return Err(NETWORK);
                }
                cmd.args([
                    "--request",
                    "POST",
                    "--url",
                    &format!("https://infinitylooper.com/api/v1/loops/{id}/download"),
                ]);
                // A retry for this loop on the same UTC day must not count twice.
                let day = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs()
                    / 86400;
                private.push_str(&format!("\nIdempotency-Key: mimshel-{id}-{day}"));
            } else {
                cmd.args(["--url", "https://infinitylooper.com/api/v1/me"]);
            }
        }
        Request::Signed(url) => {
            if !storage_url(url) {
                return Err(NETWORK);
            }
            // The one-time URL is also a credential. Never put it in argv.
            cmd.args(["--config", "-"]);
            private.push_str("url = \"");
            private.push_str(url);
            private.push('"');
        }
    }
    cmd.stdin(if private.is_empty() {
        Stdio::null()
    } else {
        Stdio::piped()
    });
    let mut child = cmd.spawn().map_err(|_| "catalog.curl")?;
    if let Some(mut input) = child.stdin.take() {
        let _ = writeln!(input, "{}", private.as_str());
    }
    let exit = loop {
        match child.try_wait() {
            Ok(Some(exit)) => break exit,
            Ok(None)
                if !cancel.load(Ordering::Relaxed)
                    && file.metadata().is_ok_and(|m| m.len() <= max) =>
            {
                std::thread::sleep(std::time::Duration::from_millis(40))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(NETWORK);
            }
        }
    };
    let mut code = String::new();
    if let Some(err) = child.stderr {
        let _ = err.take(16).read_to_string(&mut code);
    }
    let len = file.metadata().map_err(|_| STORAGE)?.len();
    match code.as_str() {
        "401" | "403" => Err(auth_error.unwrap_or(NETWORK)),
        "429" => Err("catalog.limit"),
        _ if exit.code() == Some(63) || len > max => Err("catalog.large"),
        _ if exit.code() == Some(23) => Err(STORAGE),
        "200" if exit.success() && len > 0 => Ok(()),
        _ => Err(NETWORK),
    }
}

pub fn bytes(url: &str, key: Option<&str>, cancel: &AtomicBool) -> Result<Vec<u8>> {
    let mut file = tempfile::tempfile().map_err(|_| STORAGE)?;
    get(url, key, &file, MIB, cancel)?;
    let mut data = Vec::new();
    file.rewind()
        .and_then(|_| file.take(MIB).read_to_end(&mut data))
        .map_err(|_| STORAGE)?;
    Ok(data)
}

pub fn search(
    lang: Language,
    query: &str,
    page: u32,
    key: &str,
    cancel: &AtomicBool,
) -> Result<Page> {
    parse(&bytes(&api_url(lang, query, page), Some(key), cancel)?)
}

pub fn thumbnail(url: &str, cancel: &AtomicBool) -> Option<tiny_skia::Pixmap> {
    let data = bytes(url, None, cancel).ok()?;
    mimshel_icons::preview_raster_fit(&data, 400, 225, mimshel_icons::Fit::Cover)
}

pub fn media_dir() -> Result<PathBuf> {
    Ok(directory("XDG_DATA_HOME", ".local/share")?.join("wallpapers"))
}

fn storage_url(url: &str) -> bool {
    let Some((host, _)) = url.strip_prefix("https://").and_then(|u| u.split_once('/')) else {
        return false;
    };
    let allowed = [
        "infinitylooper.com",
        "r2.cloudflarestorage.com",
        "amazonaws.com",
        "storage.googleapis.com",
        "backblazeb2.com",
        "b-cdn.net",
        "blob.core.windows.net",
        "digitaloceanspaces.com",
    ];
    url.len() <= 8192
        && url
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\'))
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'))
        && allowed
            .iter()
            .any(|d| host == *d || host.strip_suffix(d).is_some_and(|s| s.ends_with('.')))
}

fn account(key: &str, id: Option<&str>, cancel: &AtomicBool) -> Result<Value> {
    let mut file = tempfile::tempfile().map_err(|_| STORAGE)?;
    transfer(Request::Account(key, id), &file, MIB, cancel)?;
    file.rewind().map_err(|_| STORAGE)?;
    serde_json::from_reader(file.take(MIB)).map_err(|_| NETWORK)
}

pub fn connect(key: &str, cancel: &AtomicBool) -> Result<u64> {
    let me = account(key, None, cancel)?;
    let left = me["remaining"].as_u64().ok_or("catalog.loop_auth")?;
    if cancel.load(Ordering::Relaxed) {
        return Err(NETWORK);
    }
    save_key(&loop_key_path()?, key)?;
    Ok(left)
}

fn original<'a>(response: &'a Value, id: &str) -> Result<(&'a str, u64)> {
    if response["loop"]["id"] != id {
        return Err(NETWORK);
    }
    let file = response["files"]
        .as_array()
        .and_then(|items| {
            items.iter().find(|f| {
                f["variant"].is_null() && f["name"].as_str().is_some_and(|s| s.ends_with(".mp4"))
            })
        })
        .ok_or(NETWORK)?;
    let bytes = file["bytes"].as_u64().filter(|n| *n > 0).ok_or(NETWORK)?;
    if bytes > 100 * MIB {
        return Err("catalog.large");
    }
    Ok((
        file["url"]
            .as_str()
            .filter(|s| storage_url(s))
            .ok_or(NETWORK)?,
        bytes,
    ))
}

pub fn fetch_video(media: &Media, preview: bool, file: &File, cancel: &AtomicBool) -> Result<()> {
    match media {
        Media::Local(_) => Err(STORAGE),
        Media::Download { url, .. } => get(url, None, file, 100 * MIB, cancel),
        Media::Loop { sample, .. } if preview => get(sample, None, file, 100 * MIB, cancel),
        Media::Loop { id, .. } => {
            let key = load_key(&loop_key_path()?).map_err(|_| "catalog.loop_auth")?;
            let response = account(key.trim(), Some(id), cancel)?;
            let (url, bytes) = original(&response, id)?;
            transfer(Request::Signed(url), file, bytes, cancel)?;
            if file.metadata().map_err(|_| STORAGE)?.len() != bytes {
                return Err(NETWORK);
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::os::unix::fs::{PermissionsExt, symlink};

    #[test]
    fn loop_download_requires_original_for_the_requested_id_and_safe_storage() {
        let id = "IL-AB-0016";
        let url = "https://test.r2.cloudflarestorage.com/b/file.mp4?sig=abc&expires=100";
        let mut v = json!({"loop":{"id":id},"files":[{"name":"portrait.mp4","variant":"vertical","bytes":3,"url":url},{"name":"original.mp4","variant":null,"bytes":741,"url":url}]});
        assert_eq!(original(&v, id), Ok((url, 741)));
        assert!(original(&v, "IL-other").is_err());
        assert!(!valid_loop_id("IL-../other"));
        for bad in [
            "https://evil.com/1",
            "https://infinitylooper.com@evil.com/1",
            "http://infinitylooper.com/a",
            "https://infinitylooper.com/a\nurl=x",
            "https://storage.infinITylooper.com.fake/video",
        ] {
            assert!(!storage_url(bad));
        }
        v["files"][1]["bytes"] = json!(101 * MIB);
        assert_eq!(original(&v, id), Err("catalog.large"));
    }

    #[test]
    fn russian_web_and_api_search_encode_one_query() {
        let ru = Language::Ru;
        let words = mimshel_core::i18n::t(ru, "pexels.query");
        assert_eq!(
            website(ru, words),
            "https://www.pexels.com/ru-ru/search/videos/%D0%BE%D0%B1%D0%BE%D0%B8%20%D0%B4%D0%BB%D1%8F%20%D1%80%D0%B0%D0%B1%D0%BE%D1%87%D0%B5%D0%B3%D0%BE%20%D1%81%D1%82%D0%BE%D0%BB%D0%B0/"
        );
        assert_eq!(
            website(Language::En, " rain/sea #1 "),
            "https://www.pexels.com/search/videos/rain%2Fsea%20%231/"
        );
        assert_eq!(
            api_url(ru, "лёд&page=4", 2),
            "https://api.pexels.com/v1/videos/search?query=%D0%BB%D1%91%D0%B4%26page%3D4&locale=ru-RU&orientation=landscape&per_page=6&page=2"
        );
    }

    #[test]
    fn prefers_720p_mp4_and_ignores_playlists_portraits_and_foreign_origins() {
        let mp4 = |w: u32, h: u32, link: &str| json!({"width":w,"height":h,"link":link,"file_type":"video/mp4"});
        let good = "https://videos.pexels.com/video-files/7/video.mp4";
        let mut v = json!({"id":7,"user":{"name":"A\nB"},"image":"https://images.pexels.com/videos/7/preview.jpg?w=4096",
        "video_files":[
            mp4(1280,720,"https://videos.pexels.com.invalid/7.mp4"),
            mp4(1280,720,"file:///tmp/no.mp4"),
            mp4(405,720,good),mp4(3840,2160,good),
            {"link":good,"width":1280,"height":720,"file_type":"application/x-mpegURL"},
            mp4(1920,1080,good),mp4(960,540,good),mp4(1280,720,good)
        ]});
        let c = clip(&v).unwrap();
        assert_eq!(
            (c.height, c.media, c.title.as_str()),
            (
                720,
                Media::Download {
                    id: 7,
                    url: good.into(),
                    extension: "mp4"
                },
                "AB"
            )
        );
        assert!(c.picture.unwrap().contains("?fit=crop&w=480"));
        v["video_files"].as_array_mut().unwrap().truncate(5);
        assert!(clip(&v).is_none());
        v["video_files"] = json!([mp4(
            640,
            360,
            "https://player.vimeo.com/external/3.sd.mp4?s=12"
        )]);
        v["image"] = json!("https://example.net/example.jpg");
        assert!(clip(&v).unwrap().picture.is_none());
        let res = json!({"videos":[null,v],"next_page":"https://foreign.invalid/"});
        let page = parse(&serde_json::to_vec(&res).unwrap()).unwrap();
        assert_eq!(page.clips.len(), 1);
        assert!(page.next);
        assert!(parse(br#"{"error":"unavailable"}"#).is_err());
    }

    #[test]
    fn key_is_private_and_never_part_of_settings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pexels.key");
        save_key(&path, "demo").unwrap();
        assert_eq!(path.metadata().unwrap().mode() & 0o777, 0o600);
        assert_eq!(&**load_key(&path).unwrap(), "demo");
        assert!(save_key(&path, "a\r\nHeader: b").is_err());
        assert!(!valid_key("") && !valid_key(&"a".repeat(257)));
        let alias = dir.path().join("alias");
        symlink(&path, &alias).unwrap();
        assert!(load_key(&alias).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(load_key(&path).is_err());
        assert!(!dir.path().join("config.toml").exists());
    }

    #[test]
    fn key_only_allowed_on_the_api_origin_and_cancel_skips_network() {
        let file = tempfile::tempfile().unwrap();
        assert_eq!(
            get(
                "https://images.pexels.com/cover.jpg",
                Some("demo"),
                &file,
                MIB,
                &AtomicBool::new(false)
            ),
            Err(AUTH)
        );
        assert_eq!(
            get(API, Some("demo"), &file, MIB, &AtomicBool::new(true)),
            Err(NETWORK)
        );
    }
}
