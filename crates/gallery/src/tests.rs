use super::*;
use std::fs;
use serde_json::json;

#[cfg(feature = "convert")]
#[test]
fn catalog_candidates_use_the_engine_shader_contract() {
    for id in ["glass-tide", "dusk-ranges"] {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("wallpapers").join(id);
        let theme = glaze_theme::LoadedTheme::load(&dir).unwrap();
        let glaze_theme::Wallpaper::Shader(shader) = theme.theme.wallpaper else { panic!() };
        let source = fs::read_to_string(dir.join(shader.source)).unwrap();
        let complete = format!("{source}\n{}", include_str!("../../wallpaper/src/prelude.wgsl"));
        glaze_theme::stack::check::wgsl(&complete, Some).unwrap();
    }
}

#[cfg(feature = "convert")]
#[test]
fn reviewed_seascape_converts_with_the_real_engine_prelude() {
    let original = include_str!("../../../themes/seascape/upstream.glsl");
    let wgsl = convert::wgsl(original).unwrap();
    assert!(wgsl.contains("CC-BY-NC-SA-3.0") && wgsl.contains("fn wallpaper("));
    assert!(convert::wgsl("unreviewed").is_err());
}

struct Scratch(PathBuf);

impl Scratch {
    fn new(label: &str) -> Self {
        let path = std::env::temp_dir().join(format!("gallery-{label}-{}-{}", std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

// Reduced from a featured-picture response for "landscape".
fn landscape() -> Value {
    json!({
        "pageid":1226206, "title":"File:Landscape_Arnisee-region.JPG", "index":1,
        "imageinfo":[{
            "width":3008, "height":2000, "size":4666555, "mime":"image/jpeg",
            "thumburl":"https://thumb.wikimedia.org/wikipedia/commons/thumb/1/14/Landscape_Arnisee-region.JPG/500px-Landscape_Arnisee-region.JPG",
            "url":"https://upload.wikimedia.org/wikipedia/commons/1/14/Landscape_Arnisee-region.JPG",
            "descriptionurl":"https://commons.wikimedia.org/wiki/File:Landscape_Arnisee-region.JPG",
            "extmetadata":{
                "Artist":{"value":"<a href=\"//commons.wikimedia.org/wiki/User:Simonizer\">Simon Koopmann</a>"},
                "Categories":{"value":"Mountains in the canton of Uri|Featured pictures of the Alps in Switzerland"},
                "LicenseShortName":{"value":"CC BY-SA 2.5"},
                "LicenseUrl":{"value":"https://creativecommons.org/licenses/by-sa/2.5"}
            }
        }]
    })
}

fn recorded(hit: Value) -> Item {
    Source::Commons.search_with(&Query::default(), &AtomicBool::new(false), |_| {
        Ok(json!({"query":{"pages":[hit]}}))
    }).unwrap().items.remove(0)
}

#[test]
fn commons_filters_licence_metadata_and_shape_then_continues() {
    let mut restricted = landscape();
    restricted["imageinfo"][0]["extmetadata"]["LicenseShortName"]["value"] = json!("CC BY-NC 3.0");
    let mut sensitive = landscape();
    sensitive["imageinfo"][0]["extmetadata"]["Categories"]["value"] = json!("Featured pictures|Medical illustrations");
    let mut wide = landscape();
    wide["imageinfo"][0]["width"] = json!(12000);
    let mut q = Query { words: "alps".into(), ..Query::default() };
    let mut requests = 0;
    let cancel = AtomicBool::new(false);
    let page = Source::Commons.search_with(&q, &cancel, |url| {
        requests += 1;
        assert!(url.contains("haswbstatement%3AP6731%3DQ63348049"));
        let rows = match requests {
            1 => json!([restricted, sensitive, wide]),
            2 => json!([landscape()]),
            _ => json!([]),
        };
        Ok(json!({"query":{"pages":rows},"continue":{"gsroffset":requests * 29}}))
    }).unwrap();
    assert_eq!(requests, 3);
    assert!(page.more);
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].title, "Landscape Arnisee-region");
    assert_eq!(page.items[0].author, "Simon Koopmann");
    assert_eq!(page.items[0].folder(), "commons-1226206");
    q.page = 2;
    let empty = Source::Commons.search_with(&q, &cancel, |url| {
        assert!(url.contains("gsroffset=87"));
        Ok(json!({"warnings":{}}))
    }).unwrap();
    assert!(empty.items.is_empty() && empty.note.is_some());
    assert!(Source::Commons.search_with(&q, &cancel, |_| {
        Ok(json!({"error":{"code":"ratelimited"}}))
    }).is_err());
}

#[test]
fn cancelled_and_invalid_downloads_publish_nothing() {
    let scratch = Scratch::new("cancel");
    let mut item = recorded(landscape());
    let stop = AtomicBool::new(false);
    let data = include_bytes!("../../../themes/coast-night/preview.jpg");
    item.bytes = Some(data.len() as u64);
    let result = item.install_from(&scratch.0, &stop, |_, _| stop.store(true, Ordering::Relaxed),
        |_, _, sink| { sink(&data[..100], None)?; sink(&data[100..], None) });
    assert_eq!(result.unwrap_err().to_string(), "Cancelled");
    stop.store(false, Ordering::Relaxed);
    assert!(item.install_from(&scratch.0, &stop, |_,_| {}, |_,_,sink| sink(&vec![1; data.len()], None)).is_err());
    assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 0);
    let path = item.install_from(&scratch.0, &stop, |_,_| {}, |_,_,sink| sink(data, None)).unwrap();
    assert!(path.join("picture.jpg").is_file());
    assert!(fs::read_to_string(path.join("credits.json")).unwrap().contains("CC BY-SA 2.5"));
    assert!(item.install(&scratch.0, &stop, |_,_| {}).is_err());
    item.id = "../../outside".into();
    assert!(item.install_from(&scratch.0, &stop, |_,_| {}, |_,_,_| panic!()).is_err());
    for bad in ["http://wallhaven.cc/x", "https://wallhaven.cc@evil/x", "https://wallhaven.cc.evil/x"] {
        assert!(http::endpoint(bad).is_err());
    }
}

#[test]
fn wallhaven_filters_and_pagination() {
    let hit = json!({"id":"9mjoy1","purity":"sfw","category":"anime","dimension_x":3840,
        "dimension_y":2160,"file_size":15842713,"file_type":"image/png","colors":["#424153","#999999"],
        "path":"https://w.wallhaven.cc/full/9m/wallhaven-9mjoy1.png","thumbs":{"large":"https://th.wallhaven.cc/lg/9m/9mjoy1.jpg"}});
    let mut rejected = hit.clone();
    rejected["purity"] = json!("sketchy");
    let data = json!({"meta":{"last_page":4}, "data":[hit,rejected]});
    let mut query = Query { page: 2, min_width: 3000, colour: Some([65,65,83]), sort: Sort::MostLiked,
        words: "sea&purity=111".into(), ..Query::default() };
    let cancel = AtomicBool::new(false);
    let result = Source::Wallhaven.search_with(&query, &cancel, |url| {
        assert!(url.contains("purity=100") && url.contains("sea%26purity%3D111"));
        assert!(url.contains("favorites") && url.contains("colors=424153"));
        Ok(data.clone())
    }).unwrap();
    assert_eq!(result.items.len(), 1);
    query.shape = Some(Shape::Portrait);
    let filtered = Source::Wallhaven.search_with(&query, &cancel, |_| Ok(data.clone())).unwrap();
    assert!(filtered.more && filtered.items.is_empty() && filtered.note.is_some());
}

#[test]
fn oldest_preview_leaves_first() {
    let dir = Scratch::new("cache");
    let name = |n: u32| dir.0.join(format!("{n:064x}.jpg"));
    fs::write(name(2), b"abc").unwrap();
    fs::File::options().write(true).open(name(2)).unwrap().set_modified(std::time::SystemTime::UNIX_EPOCH).unwrap();
    fs::write(name(1), b"abc").unwrap();
    fs::write(dir.0.join("mine.jpg"), b"keep").unwrap();
    fetch::trim(&dir.0, 3).unwrap();
    assert!(!name(2).exists() && name(1).exists() && dir.0.join("mine.jpg").exists());
}

#[test]
fn only_rated_subscriptions_in_place() {
    let dir = Scratch::new("workshop");
    for (n, rating, kind) in [(10, "Everyone", "video"), (11, "Mature", "web"), (12, "", "scene"), (13, "Everyone", "application")] {
        let folder = dir.0.join(format!("steamapps/workshop/content/431960/{n}"));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("project.json"), json!({"contentrating":rating, "type":kind}).to_string()).unwrap();
    }
    let items = subscriptions(std::slice::from_ref(&dir.0));
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].id(), "10");
    assert!(workshop_url("water & sky").ends_with("water%20%26%20sky"));
}

fn live(source: Source) -> Result<()> {
    let stop = AtomicBool::new(false);
    let query = Query { min_width: 1920, min_height: 1080, ..Query::default() };
    let page = source.search(&query, &stop)?;
    println!("{source:?} {} results, more {}, {:?}", page.items.len(), page.more, page.note);
    let first = page.items.first().expect("a result");
    println!("{} {:?} {} {}", first.title, first.pixels, first.licence, first.page_url);
    let scratch = Scratch::new("live");
    println!("preview {} bytes", first.preview(&scratch.0, &stop)?.metadata()?.len());
    Ok(())
}

#[test]
#[ignore = "contacts Wikimedia Commons"]
fn live_commons() -> Result<()> { live(Source::Commons) }
#[test]
#[ignore = "contacts Wallhaven"]
fn live_wallhaven() -> Result<()> { live(Source::Wallhaven) }
