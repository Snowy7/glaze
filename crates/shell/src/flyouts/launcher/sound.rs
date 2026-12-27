//! `mute spotify`, `unmute discord`, `volume chrome 40`: the sound of one program, of those that
//! have any now. `mute` alone lists the ones that are playing.

use glaze_bars::flyouts::mixer::Session;
use glaze_ui::icons::Icon;

use super::item::{Art, Item, Run};

/// What a program's sound becomes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum To {
    Muted(bool),
    Level(u8),
}

/// What `query` wants, and the part of a name it says.
pub fn asked(query: &str) -> Option<(To, &str)> {
    let query = query.trim();
    let (word, rest) = query.split_once(char::is_whitespace).unwrap_or((query, ""));
    match word.to_lowercase().as_str() {
        "mute" | "silence" => Some((To::Muted(true), rest.trim())),
        "unmute" => Some((To::Muted(false), rest.trim())),
        "volume" | "vol" => {
            let (name, level) = rest.trim().rsplit_once(char::is_whitespace)?;
            let level = level.trim_end_matches('%').parse().ok().filter(|n| *n <= 100)?;
            Some((To::Level(level), name.trim()))
        }
        _ => None,
    }
}

/// The programs `query` can mean. One that is muted already is offered its sound back.
pub fn rows(query: &str, sessions: &[Session]) -> Vec<Item> {
    let Some((to, part)) = asked(query) else { return Vec::new() };
    let part = part.to_lowercase();
    let mut rows: Vec<Item> = Vec::new();
    for s in sessions.iter().filter(|s| !s.system) {
        // A program can have several; its name stands for all of them.
        let of = || sessions.iter().filter(|other| other.name == s.name);
        let (muted, active) = (of().all(|s| s.muted), of().any(|s| s.active));
        let fits = if part.is_empty() { active || muted } else { s.name.to_lowercase().contains(&part) };
        let id = format!("sound:{}", s.name);
        if !fits || to == To::Muted(false) && !muted || rows.iter().any(|row| row.id == id) {
            continue;
        }
        let (to, name) = match to {
            To::Level(level) => (to, format!("Set {} to {level}%", s.name)),
            To::Muted(_) if muted => (To::Muted(false), format!("Unmute {}", s.name)),
            To::Muted(_) => (To::Muted(true), format!("Mute {}", s.name)),
        };
        let art = if s.icon.is_some() { Art::Picture(s.icon.clone()) } else { Art::Icon(Icon::Speaker) };
        let row = Item::new(id, name, art, Run::Sound(s.name.clone(), to));
        rows.push(if active { row.detail("Playing now") } else { row });
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(name: &str, active: bool, muted: bool) -> Session {
        Session { id: name.into(), name: name.into(), icon: None, level: 1.0, muted, system: name == "System sounds", active }
    }

    #[test]
    fn a_program_is_muted_by_a_part_of_its_name() {
        let all = [session("System sounds", true, false), session("Spotify", true, false), session("Spotify", false, true), session("Discord", false, true), session("Chrome", false, false)];
        let named = |query: &str| rows(query, &all).into_iter().map(|row| row.name).collect::<Vec<_>>();
        assert_eq!(named("mute spot"), ["Mute Spotify"]);
        assert_eq!(named("Unmute "), ["Unmute Discord"]);
        assert_eq!(named("mute"), ["Mute Spotify", "Unmute Discord"]);
        assert_eq!(named("vol chrome 40%"), ["Set Chrome to 40%"]);
        for none in ["volume 40", "volume chrome", "volume chrome 140", "mute teams", "muted"] {
            assert!(named(none).is_empty(), "{none}");
        }
    }
}
