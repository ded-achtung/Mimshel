//! Public search endpoints. Keep provider cursors opaque and never use a
//! result as a request URL with credentials. Only request still posters.
use super::client::{self, Clip, MIB, Media, NETWORK, Result, encode};
use mimshel_core::i18n::{Language, t};
use mimshel_settings::view::catalog::{Category, PER_PAGE};
use serde_json::Value;
use std::sync::atomic::AtomicBool;

#[derive(Clone, Debug)]
pub struct Query {
    pub category: Category,
    pub text: String,
    pub lang: Language,
}

impl Query {
    pub fn pexels(&self) -> String {
        match (self.category, self.text.is_empty()) {
            (Category::All | Category::Local, true) => t(self.lang, "pexels.query").into(),
            (Category::All | Category::Local, false) => self.text.clone(),
            (cat, _) => format!("{} {}", cat.label(self.lang), self.text)
                .trim()
                .to_owned(),
        }
    }

    // Public theme names use English. Translate common search terms, leaving
    // names and other free-form queries intact.
    fn words(&self) -> String {
        self.text
            .split_whitespace()
            .map(|word| match word.to_lowercase().as_str() {
                "природа" | "自然" => "nature",
                "звёзды" | "звезды" | "星星" => "stars",
                "небо" | "天空" => "sky",
                "космос" | "太空" => "space",
                "луна" | "月亮" => "moon",
                "солнце" | "太阳" | "太陽" => "sun",
                "город" | "城市" => "city",
                "ночь" | "ночной" | "ночная" | "夜晚" => "night",
                "горы" | "гора" | "山脉" | "山脈" => "mountains",
                "вода" | "水景" => "water",
                "море" | "океан" | "海洋" => "ocean",
                "волны" | "海浪" => "waves",
                "река" | "реки" | "河流" => "river",
                "озеро" | "озёра" | "湖" => "lake",
                "водопад" | "водопады" | "瀑布" => "waterfall",
                "дождь" | "дождик" | "雨" => "rain",
                "лес" | "森林" => "forest",
                "камин" | "壁炉" | "壁爐" => "fireplace",
                "огонь" | "火" => "fire",
                "снег" | "雪" => "snow",
                "зима" | "冬天" => "winter",
                "закат" | "закаты" | "日落" => "sunset",
                "абстракция" | "抽象" => "abstract",
                "кот" | "кошка" | "коты" | "猫" | "貓" => "cat",
                _ => word,
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn theme(&self) -> Option<&'static str> {
        use Category::*;
        Some(match self.category {
            All | Local => return None,
            Nature => "forest",
            Mountains => "mountains",
            Water => "ocean",
            Rain => "rain",
            Winter => "snow",
            Sunset => "sunset",
            City => "city-night",
            Space => "space",
            Fireplace => "fireplace",
            Abstract => "abstract",
        })
    }

    fn loops_url(&self, cursor: &str) -> String {
        let mut url = format!(
            "https://infinitylooper.com/api/v1/loops?orientation=landscape&limit={PER_PAGE}"
        );
        if let Some(theme) = self.theme() {
            url.push_str(&format!("&theme={theme}"));
        }
        if !self.text.is_empty() {
            url.push_str(&format!("&q={}", encode(&self.words())));
        }
        if !cursor.is_empty() {
            url.push_str(&format!("&cursor={}", encode(cursor)));
        }
        url
    }

    fn commons_url(&self, cursor: &str) -> String {
        use Category::*;
        let base = "https://commons.wikimedia.org/w/api.php?action=query&prop=videoinfo&viprop=url%7Csize%7Cmime%7Cderivatives%7Cextmetadata&viurlwidth=400&format=json&formatversion=2";
        let words = self.words();
        // These themes have no matching video category. Stable Commons page
        // IDs also work while full-text search is overloaded. Always fetch
        // the current media, license and thumbnail from the original page.
        let selection = match (self.category, words.as_str()) {
            (All, "") => Some(
                "50975832|84288035|47088486|108190872|123585137|141534602|149627703|180974135|39905852|187684378",
            ),
            (City, "") | (All, "night city") => {
                Some("24404320|49791414|84288035|115344735|132825072|187684378")
            }
            (Fireplace, "") | (All, "fireplace") => Some("39905852|99849838|182112567|182293615"),
            (Abstract, "") | (All, "abstract") => Some(
                "108190518|108190833|108190872|108190898|108214625|108214710|110026097|110026098|110026118|157821923",
            ),
            _ => None,
        };
        if let Some(ids) = selection {
            return format!("{base}&pageids={}", encode(ids));
        }
        let topic = match self.category {
            All | Local => match words.as_str() {
                "waterfall" | "water" => Some("waterfalls"),
                "nature" | "forest" => Some("forests"),
                "mountains" => Some("mountains"),
                "rain" => Some("rain"),
                "snow" | "winter" => Some("snow"),
                "sunset" => Some("sunsets"),
                "space" | "moon" => Some("the Moon"),
                "sun" => Some("the Sun"),
                "lake" => Some("lakes"),
                "river" => Some("rivers"),
                _ => None,
            },
            Nature => Some("forests"),
            Mountains => Some("mountains"),
            Water => Some("waterfalls"),
            Rain => Some("rain"),
            Winter => Some("snow"),
            Sunset => Some("sunsets"),
            Space => Some("the Moon"),
            City | Fireplace | Abstract => None,
        };
        if let Some(topic) = topic
            && (self.category == All || words.is_empty())
        {
            let category = encode(&format!("Category:Videos of {topic}"));
            let mut url = format!(
                "{base}&generator=categorymembers&gcmtitle={category}&gcmtype=file&gcmlimit=18"
            );
            if !cursor.is_empty() {
                url.push_str(&format!(
                    "&gcmcontinue={}&continue=gcmcontinue%7C%7C",
                    encode(cursor)
                ));
            }
            return url;
        }
        let topic = if self.category == All {
            ""
        } else {
            self.category.label(Language::En)
        };
        let query = encode(&format!("filetype:video {topic} {words}"));
        let mut url =
            format!("{base}&generator=search&gsrnamespace=6&gsrlimit=14&gsrsearch={query}");
        if !cursor.is_empty() {
            url.push_str(&format!("&gsroffset={}", encode(cursor)));
        }
        url
    }
}

pub type Results = (Vec<Clip>, Option<String>);

fn text(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(128).collect()
}

fn cursor(v: &Value) -> Option<String> {
    v.as_str()
        .filter(|c| !c.is_empty() && c.len() <= 1024)
        .map(str::to_owned)
}

pub fn loops(query: &Query, after: &str, cancel: &AtomicBool) -> Result<Results> {
    let data = client::bytes(&query.loops_url(after), None, cancel)?;
    parse_loops(&data)
}

fn parse_loops(data: &[u8]) -> Result<Results> {
    let v: Value = serde_json::from_slice(data).map_err(|_| NETWORK)?;
    let clips = v["data"]
        .as_array()
        .ok_or(NETWORK)?
        .iter()
        .take(PER_PAGE)
        .filter_map(|row| {
            let file = &row["file"];
            let height = file["height"].as_u64()?;
            let url = row["url"].as_str()?;
            let poster = row["poster_url"].as_str()?;
            let id = row["id"].as_str().filter(|id| client::valid_loop_id(id))?;
            let sample = row["preview_url"].as_str().filter(|s| {
                s.starts_with("https://infinitylooper.com/previews/") && s.ends_with(".mp4")
            })?;
            if height == 0
                || file["width"].as_u64()? <= height
                || !url.starts_with("https://infinitylooper.com/free/")
                || !poster.starts_with("https://infinitylooper.com/free/posters/")
            {
                return None;
            }
            let title = row["title"].as_str()?;
            Some(Clip {
                title: text(title.strip_suffix(" animated background").unwrap_or(title)),
                source: "InfinityLooper",
                credit: text(row["licence"]["credit"].as_str().unwrap_or_default()),
                page: Some(url.into()),
                height,
                duration: file["duration_seconds"].as_f64()?.round() as u64,
                picture: Some(poster.into()),
                media: Media::Loop {
                    id: id.into(),
                    sample: sample.into(),
                },
            })
        })
        .collect();
    Ok((clips, cursor(&v["next_cursor"])))
}

pub fn commons(query: &Query, after: &str, cancel: &AtomicBool) -> Result<Results> {
    let data = client::bytes(&query.commons_url(after), None, cancel)?;
    parse_commons(&data)
}

fn parse_commons(data: &[u8]) -> Result<Results> {
    let v: Value = serde_json::from_slice(data).map_err(|_| NETWORK)?;
    if v.get("error").is_some()
        || !v.is_object()
        || (v.get("query").is_none()
            && v.get("batchcomplete").is_none()
            && v.get("continue").is_none())
    {
        return Err(NETWORK);
    }
    let next = cursor(&v["continue"]["gcmcontinue"])
        .or_else(|| v["continue"]["gsroffset"].as_u64().map(|n| n.to_string()));
    let clips = v["query"]["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .take(18)
        .filter_map(commons_clip)
        .collect();
    Ok((clips, next))
}

fn commons_clip(row: &Value) -> Option<Clip> {
    let video = &row["videoinfo"][0];
    let id = row["pageid"].as_u64()?;
    let duration = video["duration"].as_f64()?;
    let poster = video["thumburl"].as_str()?;
    if !(3.0..=120.).contains(&duration)
        || video["width"].as_u64()? <= video["height"].as_u64()?
        || !poster.starts_with("https://thumb.wikimedia.org/wikipedia/commons/")
    {
        return None;
    }
    let variants = video["derivatives"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let src = item["src"].as_str()?;
            let size = (item["bandwidth"].as_u64()? as f64 * duration / 8.) as u64;
            Some((item["height"].as_u64()?, item["width"].as_u64()?, src, size))
        });
    let original = (
        video["height"].as_u64()?,
        video["width"].as_u64()?,
        video["url"].as_str()?,
        video["size"].as_u64()?,
    );
    let (height, _, url, _) = variants
        .chain([original])
        .filter(|&(h, w, url, bytes)| {
            (480..=1080).contains(&h)
                && w > h
                && w <= 2560
                && (1..=100 * MIB).contains(&bytes)
                && url.starts_with("https://upload.wikimedia.org/wikipedia/commons/")
                && url
                    .split('?')
                    .next()
                    .is_some_and(|path| path.to_ascii_lowercase().ends_with(".webm"))
        })
        .min_by_key(|&(h, _, _, size)| (h < 720, h.abs_diff(720), size))?;
    let name = row["title"].as_str()?.strip_prefix("File:")?;
    Some(Clip {
        title: text(name.rsplit_once('.').map_or(name, |n| n.0)),
        source: "Wikimedia",
        credit: text(
            video["extmetadata"]["LicenseShortName"]["value"]
                .as_str()
                .unwrap_or_default(),
        ),
        page: Some(format!(
            "https://commons.wikimedia.org/wiki/Special:Redirect/page/{id}"
        )),
        height,
        duration: duration.round() as u64,
        picture: Some(poster.into()),
        media: Media::Download {
            id,
            url: url.into(),
            extension: "webm",
        },
    })
}

/// Two uncaptioned SDO views from the NASA SVS video collection, with the
/// original source and credits. Do not fetch a movie while browsing.
pub fn solar(query: &Query) -> Vec<Clip> {
    let words = query.words().to_lowercase();
    if !matches!(query.category, Category::Space | Category::All)
        || !matches!(words.as_str(), "" | "space" | "sun" | "solar" | "nasa")
    {
        return vec![];
    }
    let base = "https://svs.gsfc.nasa.gov/vis/a000000/a004300/a004323/June2015LimbLoops_";
    [
        (
            442266,
            "catalog.sun",
            "304A_stand.HD1080i.00256_print.jpg",
            "304A_1080p.mp4",
        ),
        (
            442273,
            "catalog.corona",
            "171A_stand.HD1080i.00992_print.jpg",
            "171A_1080p30.mp4",
        ),
    ]
    .into_iter()
    .map(|(id, key, image, video)| Clip {
        title: t(query.lang, key).into(),
        source: "NASA",
        credit: "SDO · T. Bridgman".into(),
        page: Some("https://svs.gsfc.nasa.gov/4323/".into()),
        height: 1080,
        duration: 0,
        picture: Some(format!("{base}{image}")),
        media: Media::Download {
            id,
            url: format!("{base}{video}"),
            extension: "mp4",
        },
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn query(category: Category, words: &str) -> Query {
        Query {
            category,
            text: words.into(),
            lang: Language::Ru,
        }
    }

    #[test]
    fn browsing_topics_does_not_depend_on_full_text_search() {
        for cat in Category::LIST {
            if cat == Category::Local {
                continue;
            }
            let url = query(cat, "").commons_url("");
            assert!(url.contains("&pageids=") || url.contains("&generator=categorymembers"));
        }
        for cat in [Category::City, Category::Fireplace, Category::Abstract] {
            let url = query(cat, "").commons_url("");
            assert_eq!(
                url,
                query(Category::All, cat.label(Language::Ru)).commons_url("")
            );
            assert!(url.contains("%7C"));
        }
    }

    #[test]
    fn russian_queries_are_scoped_and_opaque_cursors_are_encoded() {
        let q = query(Category::Rain, "лес & /");
        let u = q.loops_url("xx=1&key=a");
        assert!(u.contains("theme=rain&q=forest%20%26%20%2F&cursor=xx%3D1%26key%3Da"));
        assert!(q.commons_url("").contains("Rain%20forest%20%26%20%2F"));
        assert_eq!(q.pexels(), "Дождь лес & /");
        let q = query(Category::All, "Дождь");
        assert!(q.commons_url("a|b").contains(
            "gcmtitle=Category%3AVideos%20of%20rain&gcmtype=file&gcmlimit=18&gcmcontinue=a%7Cb"
        ));
        assert!(q.loops_url("").ends_with("&q=rain"));
        assert_eq!(q.pexels(), "Дождь");
        assert_eq!(query(Category::All, "").pexels(), "обои для рабочего стола");
        assert_eq!(solar(&query(Category::Space, "")).len(), 2);
        assert!(solar(&query(Category::Local, "")).is_empty());
    }

    #[test]
    fn infinitylooper_offers_the_download_page_and_never_uses_sample_as_wallpaper() {
        let mut item = json!({"id":"IL-AB-0016","title":"Sunset animated background","url":"https://infinitylooper.com/free/animated-backgrounds/sunset",
            "poster_url":"https://infinitylooper.com/free/posters/hd/test.webp",
            "preview_url":"https://infinitylooper.com/previews/test.mp4",
            "file":{"width":1920,"height":1080,"duration_seconds":8.6}});
        let mut items = vec![item.clone()];
        item["poster_url"] = json!("https://infinitylooper.com.other/free/posters/test.webp");
        items.push(item.clone());
        item = items[0].clone();
        item["preview_url"] = json!("https://example.com/preview.mp4");
        items.push(item.clone());
        item = items[0].clone();
        item["url"] = json!("file:///tmp/no");
        items.push(item);
        let data = json!({"data":items,"next_cursor":"opaque"}).to_string();
        let (clips, cursor) = parse_loops(data.as_bytes()).unwrap();
        assert_eq!(cursor.as_deref(), Some("opaque"));
        assert_eq!(clips.len(), 1);
        assert_eq!(clips[0].title, "Sunset");
        assert!(
            matches!(&clips[0].media, Media::Loop {id,sample} if id == "IL-AB-0016" && sample.ends_with("/test.mp4"))
        );
        assert!(clips[0].card(Language::Ru).account);
        assert_eq!(clips[0].duration, 9);
    }

    #[test]
    fn commons_prefers_light_hd_and_checks_both_file_and_thumbnail_origins() {
        let mut item = json!({"pageid":27,"title":"File:Ice.webm","videoinfo":[{
        "duration":11.9,"width":3840,"height":2160,"size":128345678,
        "thumburl":"https://thumb.wikimedia.org/wikipedia/commons/thumb/test.jpg",
        "url":"https://upload.wikimedia.org/wikipedia/commons/test.webm",
        "extmetadata":{"LicenseShortName":{"value":"CC BY 4.0"}},
        "derivatives":[
            {"width":1280,"height":720,"src":"https://upload.wikimedia.org.bad/wikipedia/commons/evil.webm","bandwidth":100},
            {"width":1920,"height":1080,"src":"https://upload.wikimedia.org/wikipedia/commons/hd.webm","bandwidth":1034321},
            {"width":1280,"height":720,"src":"https://upload.wikimedia.org/wikipedia/commons/a.webm","bandwidth":423111}
        ]}]});
        let data = json!({"query":{"pages":[item]},"continue":{"gsroffset":14}}).to_string();
        let (clips, more) = parse_commons(data.as_bytes()).unwrap();
        assert_eq!(more.as_deref(), Some("14"));
        assert_eq!(clips[0].credit, "CC BY 4.0");
        assert_eq!(clips[0].title, "Ice");
        assert_eq!(
            clips[0].media,
            Media::Download {
                id: 27,
                url: "https://upload.wikimedia.org/wikipedia/commons/a.webm".into(),
                extension: "webm"
            }
        );
        item["videoinfo"][0]["thumburl"] = json!("https://example.net/test.jpg");
        assert!(commons_clip(&item).is_none());
        item["videoinfo"][0]["thumburl"] =
            json!("https://thumb.wikimedia.org/wikipedia/commons/thumb/test.jpg");
        item["videoinfo"][0]["derivatives"] = json!([]);
        assert!(commons_clip(&item).is_none());
        assert!(parse_commons(br#"{"error":{"code":"busy"}}"#).is_err());
    }
}
