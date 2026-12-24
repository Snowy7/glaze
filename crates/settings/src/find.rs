//! The search: every setting and every part of a page, by its name and by the words people use.
use crate::{app::App, pages, setting, ui};
use glaze_app::glaze_ui::{Event, el::{El, Modifiers}, icons::Icon};
use glaze_config::programs::Page;

/// What a search can lead to.
#[derive(Clone, Copy)]
pub struct Place {
    pub page: Page,
    /// The row's name on its page; empty for the page itself.
    pub row: &'static str,
    pub words: &'static str,
}

fn places() -> impl Iterator<Item = Place> {
    let pages = Page::ALL.into_iter().map(|page| Place { page, row: "", words: pages::words(page) });
    let settings = setting::all().map(|(page, s)| Place { page, row: s.label, words: s.words });
    // A row with its page's own name ("Bluetooth") is found as the page.
    pages.chain(settings.chain(pages::ROWS.iter().copied()).filter(|place| place.row != pages::name(place.page)))
}

/// Whether every word asked for is in a row's name, its other words or its page's.
pub fn matches(asked: &str, page: Page, name: &str, words: &str) -> bool {
    let all = format!("{name} {words} {} {}", pages::name(page), pages::words(page)).to_lowercase();
    asked.to_lowercase().split_whitespace().all(|part| all.contains(part))
}

/// Best first: names that begin with the words, then names that have them, then other words.
fn found(asked: &str) -> Vec<Place> {
    let asked = asked.trim().to_lowercase();
    let parts: Vec<_> = asked.split_whitespace().collect();
    let mut found: Vec<_> = places()
        .filter_map(|place| {
            let name = if place.row.is_empty() { pages::name(place.page) } else { place.row }.to_lowercase();
            let all = format!("{name} {} {}", place.words, pages::name(place.page).to_lowercase());
            if !parts.iter().all(|part| all.contains(part)) {
                return None;
            }
            let rank = if name.starts_with(&asked) { 0 } else if name.contains(&asked) { 1 } else { 2 };
            Some((rank, place))
        })
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, place)| place).take(12).collect()
}

fn open(app: &mut App, place: Place) {
    if place.row.is_empty() { app.go(place.page) } else { app.show(place.page, place.row) }
}

pub fn first(app: &mut App) {
    if let Some(&place) = found(&app.search).first() {
        open(app, place);
    }
}

pub fn results(app: &App) -> El<App> {
    let rows = found(&app.search).into_iter().map(|place| {
        let page = pages::name(place.page);
        let (name, under) = if place.row.is_empty() { (page, "") } else { (place.row, page) };
        ui::Row::new(name)
            .key(format!("found/{page}/{name}"))
            .detail(under)
            .icon(pages::glyph(place.page))
            .link(app, Icon::ChevronRight, move |app| open(app, place))
    });
    ui::group("", rows).unwrap_or_else(|| ui::note(format!("Nothing here is called “{}”.", app.search.trim())))
}

pub fn shortcut(app: &mut App, event: &Event, mods: Modifiers) -> bool {
    const F5: u16 = 0x74;
    match event {
        Event::Key(0x1B) if app.ask.is_none() && app.search.is_empty() && app.subpage.is_some() => app.go(app.page),
        Event::Key(F5) => app.load(),
        Event::Key(0x46) if mods.ctrl => app.window.focus(ui::SEARCH),
        _ => return false,
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_find_settings_by_their_own_words() {
        let first = |asked: &str| found(asked).first().map(|place| (place.page, place.row));
        assert_eq!(first("wifi").map(|(page, _)| page), Some(Page::Network));
        assert_eq!(first("blue light"), Some((Page::Display, "Night light")));
        assert_eq!(first("NIGHT light"), Some((Page::Display, "Night light")));
        assert_eq!(first("uninstall").map(|(page, _)| page), Some(Page::Apps));
        assert_eq!(first("vpn"), Some((Page::Network, "VPN")));
        assert_eq!(first("bitlocker"), Some((Page::Privacy, "Security")));
        assert!(found("no such thing").is_empty());
    }
}
