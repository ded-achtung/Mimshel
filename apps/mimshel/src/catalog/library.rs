//! The user's visible library, existing catalog downloads and a single
//! private, short-lived preview. Saving a file never changes the desktop.
use super::client::{self, Clip, Media, Result, STORAGE};
use mimshel_core::{i18n::Language, wallpaper};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::{Duration, Instant};
use tempfile::{Builder, NamedTempFile};

pub fn folder(lang: Language) -> Result<PathBuf> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .ok_or(STORAGE)?;
    let names = match lang.resolve() {
        Language::Ru => ["Обои", "Wallpapers"],
        _ => ["Wallpapers", "Обои"],
    };
    let dir = home.join(names[0]);
    let other = home.join(names[1]);
    // Keep using a collection after switching the shell language.
    Ok(if !dir.exists() && other.is_dir() {
        other
    } else {
        dir
    })
}

pub fn ensure(lang: Language) -> Result<PathBuf> {
    let dir = folder(lang)?;
    fs::create_dir_all(&dir).map_err(|_| STORAGE)?;
    Ok(dir)
}

fn scan(dir: &Path, videos_only: bool) -> Vec<String> {
    let Ok(items) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<_> = items
        .flatten()
        .filter(|f| {
            !f.file_name().as_encoded_bytes().starts_with(b".")
                && f.file_type().is_ok_and(|t| t.is_file())
        })
        .map(|f| f.path())
        .filter(|p| {
            if videos_only {
                p.to_str().is_some_and(wallpaper::video)
            } else {
                wallpaper::supported(p)
            }
        })
        .filter(|p| p.metadata().is_ok_and(|m| m.len() > 0))
        .filter_map(|p| p.into_os_string().into_string().ok())
        .collect();
    // Prefer "clip.mp4" to "clip (2).mp4" when both contain the same video.
    files.sort_by(|a, b| {
        Path::new(a)
            .file_stem()
            .cmp(&Path::new(b).file_stem())
            .then_with(|| a.cmp(b))
    });
    files
}

pub fn collection(lang: Language) -> Vec<String> {
    let mut files = folder(lang).map(|p| scan(&p, false)).unwrap_or_default();
    if let Ok(legacy) = client::media_dir() {
        for source in ["Wikimedia", "NASA", "Pexels", "InfinityLooper"] {
            files.extend(scan(&legacy.join(source), false));
        }
    }
    if let Some(dir) = mimshel_folder::places::downloads_dir() {
        files.extend(scan(&dir, true));
    }
    files
}

// Only compare files of the same size, off the UI thread. A matching name
// or size alone is never enough to hide a different video.
fn same_video(a: &Path, b: &Path, cancel: &AtomicBool) -> std::io::Result<bool> {
    if a == b {
        return Ok(true);
    }
    let (left, right) = (a.metadata()?, b.symlink_metadata()?);
    if !left.is_file() || !right.is_file() || left.len() != right.len() {
        return Ok(false);
    }
    if (left.dev(), left.ino()) == (right.dev(), right.ino()) {
        return Ok(true);
    }
    let (mut a, mut b) = (File::open(a)?, File::open(b)?);
    let (mut x, mut y) = (vec![0; 65536], vec![0; 65536]);
    while !cancel.load(Ordering::Relaxed) {
        let n = a.read(&mut x)?;
        if n == 0 {
            return Ok(b.read(&mut y)? == 0);
        }
        b.read_exact(&mut y[..n])?;
        if x[..n] != y[..n] {
            return Ok(false);
        }
    }
    Ok(false)
}

/// Keep the current selection or explicit import first, then the library,
/// then Downloads. Group before pagination so built-ins cannot bury videos.
pub fn prioritize(paths: &mut Vec<String>, cancel: &AtomicBool) {
    paths.sort_by_key(|s| (!wallpaper::video(s), !Path::new(s).is_absolute()));
    let mut by_size: HashMap<u64, Vec<PathBuf>> = HashMap::new();
    paths.retain(|s| {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        if !wallpaper::video(s) {
            return true;
        }
        let path = Path::new(s);
        let Ok(meta) = path.metadata() else {
            return false;
        };
        if !meta.is_file() || meta.len() == 0 {
            return false;
        }
        let others = by_size.entry(meta.len()).or_default();
        if others
            .iter()
            .any(|other| same_video(path, other, cancel).unwrap_or(false))
        {
            return false;
        }
        others.push(path.to_owned());
        true
    });
}

fn name(clip: &Clip) -> Option<String> {
    let (id, ext) = match &clip.media {
        Media::Local(_) => return None,
        Media::Download { id, extension, .. } => (id.to_string(), *extension),
        Media::Loop { id, .. } => (id.clone(), "mp4"),
    };
    Some(format!("{}-{id}-{}p.{ext}", clip.source, clip.height))
}

pub fn saved(clip: &Clip, lang: Language) -> Option<String> {
    if let Media::Local(value) = &clip.media {
        return Some(value.clone());
    }
    let file = name(clip)?;
    [
        folder(lang).ok(),
        client::media_dir().ok().map(|p| p.join(clip.source)),
    ]
    .into_iter()
    .flatten()
    .map(|dir| dir.join(&file))
    .find(|path| {
        path.symlink_metadata()
            .is_ok_and(|m| m.is_file() && m.len() > 0)
    })?
    .into_os_string()
    .into_string()
    .ok()
}

#[derive(Clone)]
pub struct Asset {
    pub value: String,
    temporary: Option<(String, Arc<NamedTempFile>)>,
}

impl Asset {
    fn original(&self, clip: &Clip) -> Option<&Path> {
        if !matches!(clip.media, Media::Download { .. }) {
            return None;
        }
        let (key, tmp) = self.temporary.as_ref()?;
        (*key == name(clip)?).then(|| tmp.path())
    }
}

fn temp(clip: &Clip, dir: Option<&Path>) -> Result<NamedTempFile> {
    let mut b = Builder::new();
    b.prefix(".mimshel-").suffix(match clip.media {
        Media::Download {
            extension: "webm", ..
        } => ".webm",
        _ => ".mp4",
    });
    match dir {
        Some(p) => b.tempfile_in(p),
        None => b.tempfile(),
    }
    .map_err(|_| STORAGE)
}

pub fn preview(
    clip: &Clip,
    lang: Language,
    cache: Option<&Asset>,
    cancel: &AtomicBool,
) -> Result<Asset> {
    if let Some(value) = saved(clip, lang) {
        return Ok(Asset {
            value,
            temporary: None,
        });
    }
    let key = name(clip).ok_or(STORAGE)?;
    if let Some(asset) = cache
        && asset
            .temporary
            .as_ref()
            .is_some_and(|(k, f)| k == &key && f.path().is_file())
    {
        return Ok(asset.clone());
    }
    let file = temp(clip, None)?;
    client::fetch_video(&clip.media, true, file.as_file(), cancel)?;
    let value = file.path().to_str().ok_or(STORAGE)?.to_owned();
    Ok(Asset {
        value,
        temporary: Some((key, Arc::new(file))),
    })
}

// Confirm an actual decodable frame before publishing a download, without
// creating permanent posters for temporary paths or for broken files.
fn validate(path: &Path, cancel: &AtomicBool) -> Result<()> {
    let invalid = "wallpaper.invalid";
    let out = tempfile::tempfile().map_err(|_| STORAGE)?;
    let mut child = mimshel_setup::movie::decoder(path, false)
        .ok_or(invalid)?
        .args([
            "-frames:v",
            "1",
            "-vf",
            "scale=2:2",
            "-pix_fmt",
            "rgba",
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdout(Stdio::from(out.try_clone().map_err(|_| STORAGE)?))
        .spawn()
        .map_err(|_| invalid)?;
    let until = Instant::now() + Duration::from_secs(8);
    loop {
        match child.try_wait() {
            Ok(Some(exit)) => {
                return if exit.success() && out.metadata().is_ok_and(|m| m.len() == 16) {
                    Ok(())
                } else {
                    Err(invalid)
                };
            }
            Ok(None) if !cancel.load(Ordering::Relaxed) && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(25))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(invalid);
            }
        }
    }
}

fn publish(tmp: NamedTempFile, dest: &Path, cancel: &AtomicBool) -> Result<String> {
    let value = dest.to_str().ok_or(STORAGE)?.to_owned();
    validate(tmp.path(), cancel)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(STORAGE);
    }
    tmp.persist_noclobber(dest).map_err(|_| STORAGE)?;
    Ok(value)
}

pub fn download(
    clip: &Clip,
    lang: Language,
    cache: Option<&Asset>,
    cancel: &AtomicBool,
) -> Result<String> {
    if let Some(value) = saved(clip, lang) {
        validate(Path::new(&value), cancel)?;
        return Ok(value);
    }
    let dir = ensure(lang)?;
    let dest = dir.join(name(clip).ok_or(STORAGE)?);
    let mut tmp = temp(clip, Some(&dir))?;
    if let Some(path) = cache.and_then(|a| a.original(clip)) {
        copy(path, tmp.as_file_mut(), cancel)?;
    } else {
        client::fetch_video(&clip.media, false, tmp.as_file(), cancel)?;
    }
    publish(tmp, &dest, cancel)
}

fn copy(src: &Path, out: &mut File, cancel: &AtomicBool) -> Result<()> {
    use std::io::Write;
    let mut input = File::open(src).map_err(|_| STORAGE)?;
    let mut buf = vec![0; 128 * 1024];
    while !cancel.load(Ordering::Relaxed) {
        let n = input.read(&mut buf).map_err(|_| STORAGE)?;
        if n == 0 {
            return Ok(());
        }
        out.write_all(&buf[..n]).map_err(|_| STORAGE)?;
    }
    Err(STORAGE)
}

pub fn import(value: &str, lang: Language, cancel: &AtomicBool) -> Result<String> {
    let path = Path::new(value);
    if !wallpaper::video(value) || !path.is_file() {
        return Err("wallpaper.invalid");
    }
    let dir = ensure(lang)?;
    if path.parent() == Some(&dir) {
        validate(path, cancel)?;
        return Ok(value.into());
    }
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or(STORAGE)?
        .trim_start_matches('.');
    let ext = path.extension().and_then(|s| s.to_str()).ok_or(STORAGE)?;
    let mut dest = dir.join(format!("{stem}.{ext}"));
    for n in 2..=1000 {
        if !dest.try_exists().map_err(|_| STORAGE)? {
            break;
        }
        if same_video(path, &dest, cancel).unwrap_or(false) {
            validate(&dest, cancel)?;
            return dest.into_os_string().into_string().map_err(|_| STORAGE);
        }
        if cancel.load(Ordering::Relaxed) {
            return Err(STORAGE);
        }
        dest = dir.join(format!("{stem} ({n}).{ext}"));
    }
    let mut tmp = Builder::new()
        .prefix(".mimshel-")
        .suffix(&format!(".{ext}"))
        .tempfile_in(&dir)
        .map_err(|_| STORAGE)?;
    copy(path, tmp.as_file_mut(), cancel)?;
    publish(tmp, &dest, cancel)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn library_only_presents_complete_wallpapers() {
        let dir = tempfile::tempdir().unwrap();
        for f in ["ice.mp4", ".partial.mp4", "1.JPG", "todo.txt"] {
            fs::write(dir.path().join(f), b"x").unwrap();
        }
        std::os::unix::fs::symlink(dir.path().join("ice.mp4"), dir.path().join("link.mp4"))
            .unwrap();
        assert_eq!(
            scan(dir.path(), false),
            ["1.JPG", "ice.mp4"].map(|v| dir.path().join(v).display().to_string())
        );
        fs::write(dir.path().join("empty.mp4"), b"").unwrap();
        fs::write(dir.path().join("film.mp4.part"), b"partial").unwrap();
        fs::write(dir.path().join("Forest.MKV"), b"video").unwrap();
        assert_eq!(
            scan(dir.path(), true),
            ["Forest.MKV", "ice.mp4"].map(|v| dir.path().join(v).display().to_string())
        );
    }

    #[test]
    fn downloads_and_imports_show_each_video_once_without_deleting_copies() {
        let root = tempfile::tempdir().unwrap();
        let library = root.path().join("Обои");
        let downloads = root.path().join("Мои загрузки");
        fs::create_dir(&library).unwrap();
        fs::create_dir(&downloads).unwrap();
        let active = library.join("cat.mp4");
        let forest = library.join("forest.mp4");
        let mut bytes = vec![3; 100000];
        for f in [active.clone(), downloads.join("cat.mp4")] {
            fs::write(f, &bytes).unwrap();
        }
        // Same length and identical first 64 KiB, different last byte.
        *bytes.last_mut().unwrap() = 4;
        for f in [
            forest.clone(),
            library.join("forest (2).mp4"),
            downloads.join("forest.mp4"),
        ] {
            fs::write(f, &bytes).unwrap();
        }
        let extra = downloads.join("new.webm");
        fs::write(&extra, b"not imported").unwrap();
        let mut paths = wallpaper::gallery(active.to_str().unwrap(), "", "");
        paths.extend(scan(&library, false));
        paths.extend(scan(&downloads, true));
        prioritize(&mut paths, &AtomicBool::new(false));
        assert_eq!(paths.len(), 9);
        assert_eq!(
            &paths[..3],
            [active, forest, extra].map(|p| p.display().to_string())
        );
        assert_eq!(scan(&library, false).len(), 3);
        assert_eq!(scan(&downloads, true).len(), 3);
        prioritize(&mut paths, &AtomicBool::new(true));
        assert!(paths.is_empty());
    }
    #[test]
    fn preview_sample_is_never_an_original() {
        let mut clip = Clip {
            title: "Film".into(),
            source: "InfinityLooper",
            credit: String::new(),
            page: None,
            height: 1080,
            duration: 1,
            picture: None,
            media: Media::Loop {
                id: "IL-AB-0011".into(),
                sample: "https://infinitylooper.com/previews/test.mp4".into(),
            },
        };
        let tmp = temp(&clip, None).unwrap();
        let path = tmp.path().to_path_buf();
        let mut asset = Asset {
            value: path.display().to_string(),
            temporary: Some((name(&clip).unwrap(), Arc::new(tmp))),
        };
        assert!(asset.original(&clip).is_none());
        clip.source = "NASA";
        clip.media = Media::Download {
            id: 42,
            url: String::new(),
            extension: "mp4",
        };
        assert!(asset.original(&clip).is_none());
        asset.temporary.as_mut().unwrap().0 = name(&clip).unwrap();
        assert_eq!(asset.original(&clip), Some(path.as_path()));
        drop(asset);
        assert!(!path.exists());
    }
}
