//! Every emoji with its name and search words, from Unicode's emoji-test 15.1 and CLDR 46
//! (THIRD-PARTY-NOTICES.md). One line each, under a `#` line per group.

use super::item::{self, Item};

const LIST: &str = include_str!("emoji.txt");

/// Each emoji with its group, in Unicode's order.
pub fn all() -> impl Iterator<Item = (&'static str, Item)> {
    let mut group = "";
    LIST.lines().filter_map(move |line| {
        if let Some(name) = line.strip_prefix('#').filter(|_| !line.contains('\t')) {
            group = name;
            return None;
        }
        let mut parts = line.split('\t');
        Some((group, item::emoji(parts.next()?, parts.next()?, parts.next().unwrap_or_default())))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_line_is_an_emoji_with_a_name_in_a_group() {
        let all: Vec<_> = all().collect();
        assert!(all.len() > 1800);
        assert!(all.iter().all(|(group, item)| !group.is_empty() && !item.name.is_empty()));
        assert_eq!(all[0].1.id, "emoji:😀");
    }
}
