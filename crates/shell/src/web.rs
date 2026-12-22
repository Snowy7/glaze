//! Web searches from the launcher and the search widget.

use glaze_bars::config::WebSearch;

/// The search page for `query`, or `None` while web search is off.
pub fn search(engine: WebSearch, query: &str) -> Option<String> {
    let page = match engine {
        WebSearch::Off => return None,
        WebSearch::Duckduckgo => "https://duckduckgo.com/?q=",
        WebSearch::Google => "https://www.google.com/search?q=",
        WebSearch::Bing => "https://www.bing.com/search?q=",
        WebSearch::Brave => "https://search.brave.com/search?q=",
        WebSearch::Ecosia => "https://www.ecosia.org/search?q=",
        WebSearch::Startpage => "https://www.startpage.com/do/search?q=",
    };
    let query = glaze_plugin_weather::http::encode(query.trim());
    Some(format!("{page}{query}"))
}

/// The address a query names, when it can hardly be anything else: `notes.txt` and `main.rs`
/// are files, not sites.
pub fn address(query: &str) -> Option<String> {
    const ENDINGS: [&str; 16] = [
        "com", "org", "net", "io", "dev", "app", "ai", "gg", "tv", "me", "co", "edu", "gov",
        "info", "wiki", "xyz",
    ];
    let query = query.trim();
    if query.contains(char::is_whitespace) {
        return None;
    }
    if query.starts_with("https://") || query.starts_with("http://") {
        return Some(query.into());
    }
    let host = query.split(['/', '?', '#']).next()?;
    let (name, ending) = host.rsplit_once('.')?;
    let site = name.starts_with("www.") || ENDINGS.iter().any(|e| ending.eq_ignore_ascii_case(e));
    let named = !name.is_empty()
        && host
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '.' | '-'));
    (site && named).then(|| format!("https://{query}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_carries_the_whole_query_and_none_is_made_while_off() {
        assert_eq!(
            search(WebSearch::Google, " c++ & rust ").unwrap(),
            "https://www.google.com/search?q=c%2B%2B%20%26%20rust"
        );
        assert_eq!(search(WebSearch::Off, "rust"), None);
    }

    #[test]
    fn only_what_is_clearly_a_site_is_an_address() {
        assert_eq!(address("github.com/a?b").unwrap(), "https://github.com/a?b");
        assert_eq!(address("www.bbc.co.uk").unwrap(), "https://www.bbc.co.uk");
        assert_eq!(
            address("http://localhost:3000").unwrap(),
            "http://localhost:3000"
        );
        for query in [
            "notes.txt",
            "main.rs",
            "me@site.com",
            ".com",
            "go to site.com",
            "c:\\a.com",
        ] {
            assert_eq!(address(query), None, "{query}");
        }
    }
}
