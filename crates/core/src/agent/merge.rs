//! Taking one change back while later ones stay. Settings are a few files, so nearly every
//! change shares its file with the next one: what counts is whether the same setting changed.

use serde_json::{Map, Value, json};

/// Puts what a change did (`before` became `after`) back in `now`, where it still is as that
/// change left it. Returns where it is not; `now` is then of no use.
pub fn take_back(before: &Value, after: &Value, now: &mut Value) -> Vec<String> {
    let mut clashes = Vec::new();
    step(before, after, now, "", &mut clashes);
    clashes
}

fn step(before: &Value, after: &Value, now: &mut Value, path: &str, clashes: &mut Vec<String>) {
    if before == after {
        return;
    }
    if let (Value::Object(before), Value::Object(after), Value::Object(now)) = (before, after, &mut *now) {
        return fields(before, after, now, path, clashes);
    }
    // Widgets are a list, but each is a thing of its own by its name.
    if let (Some(before), Some(after), Some(mut named)) = (by_name(before), by_name(after), by_name(now)) {
        fields(&before, &after, &mut named, path, clashes);
        let order: Vec<_> = now.as_array().into_iter().flatten().filter_map(|w| w["instance"].as_str().map(str::to_owned)).collect();
        let mut list: Vec<_> = order.iter().filter_map(|name| named.remove(name)).collect();
        list.extend(named.into_iter().map(|(_, widget)| widget));
        *now = list.into();
        return;
    }
    if now == after {
        *now = before.clone();
    } else {
        clashes.push(path.to_owned());
    }
}

fn fields(before: &Map<String, Value>, after: &Map<String, Value>, now: &mut Map<String, Value>, path: &str, clashes: &mut Vec<String>) {
    let added = after.keys().filter(|key| !before.contains_key(*key));
    for key in before.keys().chain(added) {
        let (old, new) = (before.get(key), after.get(key));
        if old == new {
            continue;
        }
        let path = format!("{path}/{key}");
        if now.get(key) == new {
            match old {
                Some(old) => now.insert(key.clone(), old.clone()),
                None => now.remove(key),
            };
            continue;
        }
        // A section that came or went with the change can have got more since.
        let empty = json!({});
        match now.get_mut(key) {
            Some(now) => step(old.unwrap_or(&empty), new.unwrap_or(&empty), now, &path, clashes),
            None => clashes.push(path),
        }
        if old.is_none() && now.get(key) == Some(&empty) {
            now.remove(key);
        }
    }
}

fn by_name(list: &Value) -> Option<Map<String, Value>> {
    list.as_array()?.iter().map(|item| Some((item["instance"].as_str()?.to_owned(), item.clone()))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_the_change_did_goes_back() {
        let before = json!({"theme": "a", "look": {"style": "solid"}});
        let after = json!({"theme": "b", "look": {"style": "liquid", "material": {"blur": 1}}});
        // Since then: another setting, one more in the new section, and one new section.
        let mut now = json!({"theme": "b", "paused": true, "look": {"style": "liquid", "material": {"blur": 1, "tint": "#fff"}}});
        assert!(take_back(&before, &after, &mut now).is_empty());
        assert_eq!(now, json!({"theme": "a", "paused": true, "look": {"style": "solid", "material": {"tint": "#fff"}}}));

        let mut now = json!({"theme": "c", "look": after["look"]});
        assert_eq!(take_back(&before, &after, &mut now), ["/theme"]);
        let mut now = json!({"theme": "b"});
        assert_eq!(take_back(&before, &after, &mut now), ["/look"]);
    }

    #[test]
    fn widgets_go_back_one_by_one() {
        let w = |name: &str, x: u32| json!({"instance": name, "cell": [x, 0]});
        let before = json!({"instances": [w("clock", 0), w("todo", 5)]});
        // It moved the clock, removed the list and added the weather.
        let after = json!({"instances": [w("clock", 9), w("weather", 20)]});
        let mut now = json!({"instances": [w("clock", 9), w("weather", 20), w("timer", 30)]});
        assert!(take_back(&before, &after, &mut now).is_empty());
        assert_eq!(now, json!({"instances": [w("clock", 0), w("timer", 30), w("todo", 5)]}));
        let mut now = json!({"instances": [w("clock", 12), w("weather", 20)]});
        assert_eq!(take_back(&before, &after, &mut now), ["/instances/clock/cell"]);
    }
}
