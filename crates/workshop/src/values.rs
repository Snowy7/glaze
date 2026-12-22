//! Values as `scene.json` and `project.json` write them: plain, as text ("0.5 0 1"), or tied to
//! one of the wallpaper's properties.

use std::cell::RefCell;
use std::collections::BTreeSet;

use serde_json::{Map, Value};

/// The wallpaper's properties and the values they have now.
#[derive(Default)]
pub struct Values {
    now: Map<String, Value>,
    /// Those something was tied to: the others change nothing.
    pub asked: RefCell<BTreeSet<String>>,
}

impl Values {
    pub fn new(now: Map<String, Value>) -> Self {
        Self { now, asked: Default::default() }
    }

    fn property(&self, name: &str) -> Option<&Value> {
        self.asked.borrow_mut().insert(name.to_owned());
        self.now.get(name)
    }

    /// What `value` comes to: `{ "user": "speed", "value": 1 }` follows the property, and
    /// scripts and animations stand still at the value they start from.
    pub fn plain<'a>(&'a self, value: &'a Value) -> &'a Value {
        let Some(tied) = value.as_object() else { return value };
        match tied.get("user") {
            Some(Value::String(name)) => self.property(name),
            // Shown only for one choice of a property.
            Some(Value::Object(user)) => user.get("name").and_then(Value::as_str).and_then(|name| self.property(name)).map(|now| {
                let wanted = user.get("condition").map(word);
                if wanted == Some(word(now)) { &Value::Bool(true) } else { &Value::Bool(false) }
            }),
            _ => None,
        }
        .or_else(|| tied.get("value"))
        .unwrap_or(value)
    }

    pub fn get<'a>(&'a self, of: &'a Value, key: &str) -> Option<&'a Value> {
        of.get(key).map(|v| self.plain(v)).filter(|v| !v.is_null())
    }

    pub fn number(&self, of: &Value, key: &str, or: f32) -> f32 {
        self.get(of, key).and_then(number).unwrap_or(or)
    }

    pub fn flag(&self, of: &Value, key: &str, or: bool) -> bool {
        match self.get(of, key) {
            Some(Value::Bool(on)) => *on,
            Some(value) => number(value).map_or(or, |n| n != 0.0),
            None => or,
        }
    }

    /// Numbers beside each other; one number counts for all of them.
    pub fn list<const N: usize>(&self, of: &Value, key: &str, or: [f32; N]) -> [f32; N] {
        self.get(of, key).and_then(list).unwrap_or(or)
    }
}

/// How a condition and a property's value compare: as words.
pub fn word(value: &Value) -> String {
    value.as_str().map_or_else(|| value.to_string(), str::to_owned)
}

pub fn number(value: &Value) -> Option<f32> {
    let n = match value {
        Value::Number(n) => n.as_f64()? as f32,
        Value::String(text) => text.split_whitespace().next()?.parse().ok()?,
        _ => return None,
    };
    n.is_finite().then_some(n)
}

pub fn list<const N: usize>(value: &Value) -> Option<[f32; N]> {
    let all: Vec<f32> = match value {
        Value::String(text) => text.split_whitespace().map(str::parse).collect::<Result<_, _>>().ok()?,
        Value::Array(items) => items.iter().map(number).collect::<Option<_>>()?,
        _ => vec![number(value)?],
    };
    if all.is_empty() || all.iter().any(|n| !n.is_finite()) {
        return None;
    }
    Some(std::array::from_fn(|i| if all.len() == 1 { all[0] } else { all.get(i).copied().unwrap_or(0.0) }))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn values_follow_the_properties_they_are_tied_to() {
        let values = Values::new(json!({ "speed": 3, "style": "2", "rain": false, "unused": 1 }).as_object().unwrap().clone());
        let of = json!({
            "speed": { "user": "speed", "value": 1 },
            "gone": { "user": "missing", "value": "0.5" },
            "rain": { "user": "rain", "value": true },
            "second": { "user": { "name": "style", "condition": "2" }, "value": false },
            "third": { "user": { "name": "style", "condition": "3" }, "value": true },
            "script": { "script": "export function update() {}", "value": "1 2 3" },
            "odd": "one two",
        });
        assert_eq!([values.number(&of, "speed", 0.0), values.number(&of, "gone", 0.0)], [3.0, 0.5]);
        assert_eq!(["rain", "second", "third", "none"].map(|key| values.flag(&of, key, true)), [false, true, false, true]);
        assert_eq!(values.list(&of, "script", [0.0; 3]), [1.0, 2.0, 3.0]);
        assert_eq!(values.list(&of, "speed", [0.0; 2]), [3.0; 2]);
        assert_eq!(values.list(&of, "odd", [7.0; 2]), [7.0; 2]);
        assert!(values.asked.borrow().iter().eq(["missing", "rain", "speed", "style"]));
    }
}
