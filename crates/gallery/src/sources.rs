use std::collections::VecDeque;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::{Mutex, atomic::AtomicBool};

use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;

use crate::{Item, Kind, Page, Query, Shape, Sort, Source, active, http};

const LIMIT: u64 = 2 * 1024 * 1024;
const BATCH: u32 = 20;

// Wallhaven accepts only its published palette, even though the UI can supply any RGB.
fn wallhaven_colour(rgb: [u8; 3]) -> [u8; 3] {
    const COLOURS: [u32; 29] = [
        0x660000, 0x990000, 0xcc0000, 0xcc3333, 0xea4c88, 0x993399, 0x663399, 0x333399,
        0x0066cc, 0x0099cc, 0x66cccc, 0x77cc33, 0x669900, 0x336600, 0x666600, 0x999900,
        0xcccc33, 0xffff00, 0xffcc33, 0xff9900, 0xff6600, 0xcc6633, 0x996633, 0x663300,
        0x000000, 0x999999, 0xcccccc, 0xffffff, 0x424153,
    ];
    COLOURS.into_iter().map(|value| {
        let [_, r, g, b] = value.to_be_bytes();
        [r, g, b]
    }).min_by_key(|&c| distance(c, rgb)).unwrap_or(rgb)
}

fn distance(a: [u8; 3], b: [u8; 3]) -> u32 {
    a.into_iter().zip(b).map(|(x, y)| u32::from(x.abs_diff(y)).pow(2)).sum()
}

// A page may have consumed several batches. Remember the exact continuation
// for More, without keeping search terms or results. Keys include all filters.
static OFFSETS: Mutex<VecDeque<(u64, u32)>> = Mutex::new(VecDeque::new());

fn key(q: &Query, page: u32) -> u64 {
    let mut hash = DefaultHasher::new();
    Query { page, ..q.clone() }.hash(&mut hash);
    hash.finish()
}

impl Source {
    pub fn search(self, q: &Query, cancel: &AtomicBool) -> Result<Page> {
        self.search_with(q, cancel, |url| {
            let bytes = http::bytes(url, LIMIT, cancel)?;
            serde_json::from_slice(&bytes).context("The site returned an unreadable list")
        })
    }

    pub(super) fn search_with(
        self, q: &Query, cancel: &AtomicBool, mut get: impl FnMut(&str) -> Result<Value>,
    ) -> Result<Page> {
        active(cancel)?;
        if q.kind.map_or(q.live, |k| k != Kind::Still) {
            return Ok(empty("This site only has still pictures."));
        }
        ensure!(q.words.len() <= 200, "Try a shorter search");
        if self == Self::Commons && q.colour.is_some() {
            return Ok(empty("Wikimedia has no colour information."));
        }
        let page = q.page.max(1);
        let mut items = Vec::new();
        let more = if self == Self::Commons {
            let page_key = key(q, page);
            let mut offset = OFFSETS.lock().ok().and_then(|list| {
                list.iter().rev().find(|(k, _)| *k == page_key).map(|(_, offset)| *offset)
            }).unwrap_or_else(|| (page - 1).saturating_mul(BATCH));
            let mut next = None;
            for attempt in 0..3 {
                active(cancel)?;
                let json = get(&commons_url(q, offset))?;
                if let Some(code) = json.get("error") {
                    if code["code"] == "ratelimited" {
                        bail!("Too many searches at once. Try again in a minute.");
                    }
                    // Cirrus can reject even the first query while under load.
                    // One retry shares the three-request budget with pagination.
                    if code["code"] == "cirrussearch-too-busy-error" && attempt == 0 {
                        for _ in 0..20 {
                            active(cancel)?;
                            std::thread::sleep(std::time::Duration::from_millis(100));
                        }
                        continue;
                    }
                    bail!("Wikimedia could not finish this search. Try again in a minute.");
                }
                let mut batch = Vec::new();
                if let Some(rows) = json["query"]["pages"].as_array() {
                    for row in rows {
                        if let Some(item) = commons(row)
                            && q.matches(&item)
                            && !items.iter().any(|i: &Item| i.id == item.id)
                        {
                            batch.push((number(&row["index"]).unwrap_or(0), item));
                        }
                    }
                } else {
                    next = None;
                    break;
                }
                batch.sort_by_key(|(index, _)| *index);
                items.extend(batch.into_iter().map(|(_, item)| item));
                next = number(&json["continue"]["gsroffset"]).filter(|&n| n > offset);
                let Some(n) = next else { break };
                if items.len() >= 12 { break; }
                offset = n;
            }
            if let Some(next) = next && let Ok(mut list) = OFFSETS.lock() {
                if list.len() >= 64 { list.pop_front(); }
                list.push_back((key(q, page.saturating_add(1)), next));
            }
            next.is_some()
        } else {
            let json = get(&wallhaven_url(q))?;
            let data = json["data"].as_array().context("Wallhaven did not send a list of pictures")?;
            items.extend(data.iter().filter_map(wallhaven).filter(|i| q.matches(i)));
            number(&json["meta"]["last_page"]).is_some_and(|last| last > page)
        };
        let note = if items.is_empty() {
            Some(if more { "No safe matches on this page. Try the next page." }
                else { "No safe pictures matched these filters." })
        } else if self == Self::Commons && q.sort == Sort::MostLiked {
            Some("Wikimedia has no likes. Showing featured pictures.")
        } else {
            None
        };
        Ok(Page { items, more, note })
    }
}

fn commons_url(q: &Query, offset: u32) -> String {
    // Only plain words can enter CirrusSearch. Neither operators nor an OR
    // supplied in the search field may bypass the featured-picture constraint.
    let words = q.words.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && !w.eq_ignore_ascii_case("or"))
        .collect::<Vec<_>>().join(" ");
    let words = if words.is_empty() { "landscape" } else { &words };
    let width = q.min_width.max(1920) - 1;
    let search = http::encode(&format!(
        "{words} haswbstatement:P6731=Q63348049 filew:>{width} -nude -naked -autopsy"
    ));
    let sort = if q.sort == Sort::Newest { "&gsrsort=create_timestamp_desc" } else { "" };
    format!("https://commons.wikimedia.org/w/api.php?action=query&format=json&formatversion=2\
        &generator=search&gsrnamespace=6&gsrlimit={BATCH}&gsroffset={offset}{sort}&gsrsearch={search}\
        &prop=imageinfo&iiprop=url%7Csize%7Cmime%7Cextmetadata&iiurlwidth=500&iiextmetadatalanguage=en\
        &iiextmetadatafilter=LicenseShortName%7CLicenseUrl%7CArtist%7CObjectName%7CCategories%7CImageDescription%7CAttribution")
}

fn wallhaven_url(q: &Query) -> String {
    let words = http::encode(q.words.trim());
    let page = q.page.max(1);
    let sorting = match q.sort {
        Sort::Relevance if words.is_empty() => "toplist&topRange=1M",
        Sort::Relevance => "relevance",
        Sort::Newest => "date_added",
        Sort::MostLiked => "favorites",
    };
    let mut url = format!(
        "https://wallhaven.cc/api/v1/search?purity=100&sorting={sorting}&order=desc&page={page}&q={words}"
    );
    if let Some([r, g, b]) = q.colour.map(wallhaven_colour) {
        url += &format!("&colors={r:02x}{g:02x}{b:02x}");
    }
    if q.min_width > 0 && q.min_height > 0 {
        url += &format!("&atleast={}x{}", q.min_width, q.min_height);
    }
    url
}

impl Query {
    fn matches(&self, item: &Item) -> bool {
        let Some((w, h)) = item.pixels else { return false };
        if !crate::fetch::fits(w, h) || w < self.min_width || h < self.min_height
            || item.bytes.is_some_and(|n| n > crate::fetch::MAX)
        {
            return false;
        }
        let shape = match self.shape {
            Some(Shape::Landscape) => w > h,
            Some(Shape::Portrait) => h > w,
            Some(Shape::Square) => w == h,
            None => (12 * h..=26 * h).contains(&(10 * w)),
        };
        shape && self.colour.is_none_or(|rgb| item.colours.contains(&wallhaven_colour(rgb)))
    }
}

fn empty(note: &'static str) -> Page {
    Page { items: vec![], more: false, note: Some(note) }
}

fn number(v: &Value) -> Option<u32> {
    u32::try_from(v.as_u64()?).ok()
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_default().to_owned()
}

fn commons(row: &Value) -> Option<Item> {
    let info = &row["imageinfo"][0];
    let w = number(&info["width"])?;
    if w < 1920 || !matches!(info["mime"].as_str()?, "image/jpeg" | "image/png") {
        return None;
    }
    let meta = &info["extmetadata"];
    let field = |key: &str| plain(meta[key]["value"].as_str().unwrap_or_default());
    let categories = field("Categories");
    let mut title = field("ObjectName");
    let filename = row["title"].as_str()?.strip_prefix("File:")?;
    if title.is_empty() {
        title = filename.rsplit_once('.').map_or(filename, |(s, _)| s).replace('_', " ");
    }
    if categories.is_empty() || sensitive(&format!(
        "{categories} {filename} {title} {}", field("ImageDescription")
    )) {
        return None;
    }
    let mut author = field("Artist");
    let licence = field("LicenseShortName");
    let licence_url = match licence.as_str() {
        "Public domain" => "https://creativecommons.org/publicdomain/mark/1.0/".to_owned(),
        "CC0" | "CC0 1.0" => "https://creativecommons.org/publicdomain/zero/1.0/".to_owned(),
        _ => {
            let (kind, version) = licence.rsplit_once(' ')?;
            let code = match kind { "CC BY" => "by", "CC BY-SA" => "by-sa", _ => return None };
            if author.is_empty() || !matches!(version, "1.0" | "2.0" | "2.5" | "3.0" | "4.0") {
                return None;
            }
            let expected = format!("https://creativecommons.org/licenses/{code}/{version}");
            let link = field("LicenseUrl").replacen("http://", "https://", 1);
            if link.trim_end_matches('/') != expected { return None; }
            format!("{expected}/")
        }
    };
    if author.is_empty() {
        author = "Unknown artist".into();
    }
    let url = info["url"].as_str()?.split('?').next()?;
    let preview = info["thumburl"].as_str()?.split('?').next()?;
    let page_url = info["descriptionurl"].as_str()?;
    if !url.starts_with("https://upload.wikimedia.org/wikipedia/commons/")
        || !(preview.starts_with("https://thumb.wikimedia.org/wikipedia/commons/thumb/")
            || preview.starts_with("https://upload.wikimedia.org/wikipedia/commons/thumb/"))
        || !page_url.starts_with("https://commons.wikimedia.org/wiki/File:")
    {
        return None;
    }
    Some(Item {
        source: Source::Commons, id: row["pageid"].as_u64()?.to_string(),
        kind: Kind::Still, title, author, licence, licence_url,
        page_url: page_url.into(), pixels: Some((w, number(&info["height"])?)),
        preview_url: preview.into(), url: url.into(), bytes: Some(info["size"].as_u64()?),
        tags: categories.split('|').map(str::to_owned).collect(), colours: vec![],
        attribution: field("Attribution"), noncommercial: false,
    })
}

// Wikimedia's descriptive fields contain HTML. Keep plain text only and never
// treat any embedded href or image as a link to fetch or open.
fn plain(html: &str) -> String {
    let mut tag = false;
    let mut out = String::new();
    for c in html.chars() {
        match c {
            '<' => { tag = true; out.push(' '); }
            '>' => tag = false,
            _ if !tag => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
        .replace("&quot;", "\"").replace("&#39;", "'").replace("&nbsp;", " ")
        .replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

fn sensitive(metadata: &str) -> bool {
    let lower = metadata.to_lowercase();
    lower.split(|c: char| !c.is_alphanumeric()).any(|word| {
        matches!(word, "war" | "wars" | "dead" | "death" | "corpse" | "blood" | "gore"
            | "gun" | "guns" | "combat" | "military" | "army" | "hospital" | "wound"
            | "sex" | "fetish" | "bikini" | "lingerie" | "topless" | "nsfw" | "wwi" | "wwii"
            | "ww1" | "ww2" | "casualties" | "cadaver" | "corpses" | "remains" | "skeleton")
            || ["nude", "nudi", "naked", "porn", "erotic", "sexual", "genital", "autops",
                "breast", "penis", "vulva", "vagina", "buttock", "underwear", "blood",
                "medical", "surg", "anatom", "injur", "violen", "murder", "battle", "disease",
                "warfare", "warship", "weapon", "bomb", "massacre", "execution", "torture"]
                .iter().any(|prefix| word.starts_with(prefix))
    })
}

fn wallhaven(v: &Value) -> Option<Item> {
    let id = v["id"].as_str()?;
    if id.is_empty() || id.len() > 64 || !id.bytes().all(|b| b.is_ascii_alphanumeric()) {
        return None;
    }
    let url = v["path"].as_str()?;
    let preview = v["thumbs"]["large"].as_str()?;
    if v["purity"] != "sfw" || !matches!(v["file_type"].as_str()?, "image/jpeg" | "image/png")
        || !url.starts_with("https://w.wallhaven.cc/full/")
        || !preview.starts_with("https://th.wallhaven.cc/lg/")
    {
        return None;
    }
    Some(Item {
        source: Source::Wallhaven, id: id.into(), kind: Kind::Still,
        title: format!("Wallhaven {id}"), author: "Unknown artist".into(),
        licence: "Personal use · rights retained by the owner".into(),
        licence_url: "https://wallhaven.cc/terms".into(),
        page_url: format!("https://wallhaven.cc/w/{id}"),
        pixels: Some((number(&v["dimension_x"])?, number(&v["dimension_y"])?)),
        preview_url: preview.into(), tags: vec![text(&v["category"])],
        colours: v["colors"].as_array()?.iter().filter_map(colour).collect(),
        noncommercial: false, bytes: v["file_size"].as_u64(),
        url: url.into(), attribution: text(&v["source"]),
    })
}

fn colour(v: &Value) -> Option<[u8; 3]> {
    let hex = v.as_str()?.strip_prefix('#')?;
    if hex.len() != 6 { return None; }
    let [_, r, g, b] = u32::from_str_radix(hex, 16).ok()?.to_be_bytes();
    Some([r, g, b])
}
