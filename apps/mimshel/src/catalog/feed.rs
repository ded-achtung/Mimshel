//! Merge one batch at a time. Only metadata survives a page change.
use super::client::{self, Clip, Media, Result};
use super::providers::{self, Query};
use mimshel_core::{i18n::t, wallpaper};
use mimshel_settings::view::catalog::{Category, PER_PAGE};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use zeroize::Zeroizing;

#[derive(Default, Clone)]
pub struct Cursors {
    loops: Option<String>,
    commons: Option<String>,
    pexels: Option<u32>,
}

impl Cursors {
    pub fn first(category: Category, connected: bool) -> Self {
        if category == Category::Local {
            return Self::default();
        }
        Self {
            loops: Some(String::new()),
            commons: Some(String::new()),
            pexels: connected.then_some(1),
        }
    }

    pub fn more(&self) -> bool {
        self.loops.is_some() || self.commons.is_some() || self.pexels.is_some()
    }
}

pub struct Batch {
    clips: Vec<Clip>,
    next: Cursors,
    pub warning: Option<String>,
    pub connected: bool,
}

#[derive(Default)]
pub struct Catalog {
    pages: Vec<Vec<Clip>>,
    seen: HashSet<String>,
    pub next: Cursors,
}

impl Catalog {
    pub fn page(&self, n: u32) -> &[Clip] {
        self.pages
            .get(n.saturating_sub(1) as usize)
            .map_or(&[], Vec::as_slice)
    }
    pub fn has_page(&self, n: u32) -> bool {
        n > 0 && n as usize <= self.pages.len()
    }
    pub fn append(&mut self, mut batch: Batch) {
        self.next = batch.next;
        batch.clips.retain(|clip| {
            self.seen.insert(match &clip.media {
                Media::Local(path) => path.clone(),
                Media::Loop { id, .. } => id.clone(),
                Media::Download { id, .. } => format!("{}-{id}", clip.source),
            })
        });
        self.pages
            .extend(batch.clips.chunks(PER_PAGE).map(<[Clip]>::to_vec));
        if self.pages.is_empty() || (batch.clips.is_empty() && self.next.more()) {
            self.pages.push(Vec::new());
        }
    }
}

fn local(q: &Query, paths: Vec<String>) -> Vec<Clip> {
    let search = q.text.to_lowercase();
    paths
        .into_iter()
        .filter_map(|path| {
            use Category::*;
            let topic = match path.as_str() {
                "space" | "live:meteor" => Space,
                "live:lagoon" => Sunset,
                "waves" => Water,
                "live:fireflies" => Nature,
                "aurora" => Abstract,
                _ => Local,
            };
            if !matches!(q.category, All | Local) && q.category != topic {
                return None;
            }
            if topic == Local && !std::path::Path::new(&path).is_file() {
                return None;
            }
            let title = wallpaper::label(q.lang, &path);
            if !search.is_empty()
                && !title.to_lowercase().contains(&search)
                && !topic.label(q.lang).to_lowercase().contains(&search)
            {
                return None;
            }
            Some(Clip {
                title,
                source: if topic == Local {
                    t(q.lang, "catalog.local")
                } else {
                    "Mimshel"
                },
                credit: String::new(),
                page: None,
                height: 0,
                duration: 0,
                picture: None,
                media: Media::Local(path),
            })
        })
        .collect()
}

fn merge(lists: [Vec<Clip>; 4]) -> Vec<Clip> {
    let mut lists = lists.map(Vec::into_iter);
    let mut result = Vec::new();
    loop {
        let n = result.len();
        for list in &mut lists {
            if let Some(clip) = list.next() {
                result.push(clip);
            }
        }
        if n == result.len() {
            return result;
        }
    }
}

fn pexels(
    q: &Query,
    page: u32,
    input: Option<Zeroizing<String>>,
    cancel: &AtomicBool,
) -> Result<client::Page> {
    let path = client::key_path()?;
    let save = input.is_some();
    let key = match input {
        Some(key) => key,
        None => client::load_key(&path)?,
    };
    let results = client::search(q.lang, &q.pexels(), page, key.trim(), cancel)?;
    if save && !cancel.load(Ordering::Relaxed) {
        client::save_key(&path, key.trim())?;
    }
    Ok(results)
}

pub fn fetch(
    q: &Query,
    initial: Option<Vec<String>>,
    cursors: Cursors,
    input: Option<Zeroizing<String>>,
    cancel: &AtomicBool,
) -> Result<Batch> {
    let connecting = input.is_some();
    // At most one concurrent metadata request per service, no key sent
    // to either public endpoint. A failed service doesn't hide other results.
    let (loops, commons, pexels) = std::thread::scope(|s| {
        let loops = cursors
            .loops
            .as_deref()
            .map(|after| s.spawn(move || providers::loops(q, after, cancel)));
        let commons = cursors
            .commons
            .as_deref()
            .map(|after| s.spawn(move || providers::commons(q, after, cancel)));
        let pexels = cursors.pexels.map(|n| pexels(q, n, input, cancel));
        (
            loops.map(|h| h.join().unwrap_or(Err(client::NETWORK))),
            commons.map(|h| h.join().unwrap_or(Err(client::NETWORK))),
            pexels,
        )
    });
    let mut next = Cursors::default();
    let mut warning = None;
    let mut public =
        |source: &str, response: Option<Result<providers::Results>>, after: &mut Option<String>| {
            match response {
                None => vec![],
                Some(Ok((clips, more))) => {
                    *after = more;
                    clips
                }
                Some(Err(key)) => {
                    warning = Some(format!("{source} · {}", t(q.lang, key)));
                    vec![]
                }
            }
        };
    let loops = public("InfinityLooper", loops, &mut next.loops);
    let mut commons = public("Wikimedia", commons, &mut next.commons);
    let pexels = match pexels {
        Some(Ok(page)) => {
            if page.next {
                next.pexels = cursors.pexels.and_then(|n| n.checked_add(1));
            }
            page.clips
        }
        Some(Err(key)) if connecting => return Err(key),
        Some(Err(key)) => {
            warning = Some(format!("Pexels · {}", t(q.lang, key)));
            vec![]
        }
        None => vec![],
    };
    let mut on_device = vec![];
    if let Some(mut paths) = initial {
        if q.category == Category::Local {
            paths.extend(super::library::collection(q.lang));
            super::library::prioritize(&mut paths, cancel);
        }
        on_device = local(q, paths);
        let solar = providers::solar(q);
        let at = usize::from(q.category == Category::All && !commons.is_empty());
        commons.splice(at..at, solar);
    }
    Ok(Batch {
        clips: merge([on_device, commons, loops, pexels]),
        next,
        warning,
        connected: connecting,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mimshel_core::i18n::Language;

    fn q(category: Category) -> Query {
        Query {
            lang: Language::Ru,
            text: String::new(),
            category,
        }
    }

    #[test]
    fn local_search_includes_builtins_and_never_uses_network_even_with_a_key() {
        let local_paths = wallpaper::gallery("space", "", "");
        let cursors = Cursors::first(Category::Local, true);
        assert!(!cursors.more());
        let request = q(Category::Local);
        let entries = local(&request, local_paths.clone());
        assert!(entries.len() >= 6);
        assert_eq!(
            entries
                .iter()
                .take(6)
                .filter(|v| v.card(Language::Ru).live)
                .count(),
            3
        );
        assert!(entries.iter().all(|v| matches!(v.media, Media::Local(_))));
        let mut sunset = q(Category::Sunset);
        let scene = local(&sunset, local_paths.clone());
        assert_eq!(scene[0].title, "Закат на озере");
        sunset.text = "закат".into();
        assert_eq!(local(&sunset, local_paths.clone()).len(), 1);
        sunset.text = "дождь".into();
        assert!(local(&sunset, local_paths).is_empty());
    }

    #[test]
    fn saved_movies_share_the_first_page_before_builtins() {
        let dir = tempfile::tempdir().unwrap();
        let active = dir.path().join("lily.mp4");
        let other = dir.path().join("forest.mp4");
        std::fs::write(&active, b"pond").unwrap();
        std::fs::write(&other, b"rain").unwrap();
        let mut paths = wallpaper::gallery(active.to_str().unwrap(), "", "");
        paths.push(other.display().to_string());
        super::super::library::prioritize(&mut paths, &AtomicBool::new(false));
        let mut request = q(Category::Local);
        let mut catalog = Catalog::default();
        catalog.append(Batch {
            clips: local(&request, paths.clone()),
            next: Cursors::default(),
            warning: None,
            connected: false,
        });
        assert_eq!(catalog.page(1)[0].title, "lily.mp4");
        assert_eq!(catalog.page(1)[1].title, "forest.mp4");
        assert_eq!(catalog.page(1)[2].source, "Mimshel");
        assert_eq!(catalog.page(2).len(), 2);
        request.text = "FOREST".into();
        assert_eq!(local(&request, paths).len(), 1);
    }

    #[test]
    fn distinct_providers_share_a_page_and_duplicate_ids_do_not_replace_results() {
        let mut catalog = Catalog::default();
        let local = local(&q(Category::All), wallpaper::gallery("space", "", ""));
        let solar = providers::solar(&q(Category::Space));
        let next = Cursors::first(Category::All, false);
        assert!(next.pexels.is_none() && next.more());
        catalog.append(Batch {
            clips: merge([local, solar.clone(), vec![], vec![]]),
            next,
            warning: None,
            connected: false,
        });
        assert_eq!(catalog.page(1).len(), PER_PAGE);
        assert_eq!(catalog.page(1)[0].source, "Mimshel");
        assert_eq!(catalog.page(1)[1].source, "NASA");
        assert!(catalog.has_page(2));
        assert_eq!(catalog.page(2).len(), 2);
        catalog.append(Batch {
            clips: solar,
            next: Cursors::default(),
            warning: None,
            connected: false,
        });
        assert!(!catalog.has_page(3) && !catalog.next.more());
        assert_eq!(catalog.page(1)[1].title, t(Language::Ru, "catalog.sun"));
    }
}
