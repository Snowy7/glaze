//! One setting of Windows, as data: the page that shows it, the search that finds it and the
//! tools agents use all come from the same entry.
use crate::{pages, reg::Flag};
use anyhow::{Context, Result, bail, ensure};
use glaze_config::programs::Page;
use serde_json::{Value as Json, json};

pub struct Setting {
    /// What agents and the app's own state call it.
    pub id: &'static str,
    pub label: &'static str,
    /// The line under it, for what the name leaves open.
    pub detail: &'static str,
    /// Other words people look for it by.
    pub words: &'static str,
    pub kind: Kind,
}

/// How it is set. A read of `None` means this PC doesn't have it, and nothing shows it.
#[derive(Clone, Copy)]
pub enum Kind {
    /// One number in the registry.
    Flag(Flag),
    Switch(fn() -> Option<bool>, fn(bool) -> Result<()>),
    /// From 0 to 1, in this many steps.
    Level(fn() -> Option<f32>, fn(f32) -> Result<()>, u32),
    /// One of a few.
    Choice(&'static [&'static str], fn() -> Option<usize>, fn(usize) -> Result<()>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Value {
    On(bool),
    Level(f32),
    Choice(usize),
}

/// Settings under one heading.
pub struct Group {
    pub title: &'static str,
    pub settings: &'static [Setting],
}

impl Setting {
    pub fn read(&self) -> Option<Value> {
        match self.kind {
            Kind::Flag(flag) => Some(Value::On(flag.read())),
            Kind::Switch(read, _) => read().map(Value::On),
            Kind::Level(read, _, _) => read().map(|level| Value::Level(level.clamp(0.0, 1.0))),
            Kind::Choice(options, read, _) => read().filter(|&at| at < options.len()).map(Value::Choice),
        }
    }

    pub fn write(&self, value: Value) -> Result<()> {
        match (self.kind, value) {
            (Kind::Flag(flag), Value::On(on)) => flag.write(on),
            (Kind::Switch(_, write), Value::On(on)) => write(on),
            (Kind::Level(_, write, _), Value::Level(level)) => write(level.clamp(0.0, 1.0)),
            (Kind::Choice(options, _, write), Value::Choice(at)) if at < options.len() => write(at),
            _ => bail!("{} does not take that.", self.label),
        }
    }

    /// The value in the words an agent reads and writes.
    pub fn to_json(&self, value: Value) -> Json {
        match (self.kind, value) {
            (_, Value::On(on)) => json!(on),
            (_, Value::Level(level)) => json!((level * 100.0).round()),
            (Kind::Choice(options, ..), Value::Choice(at)) => json!(options.get(at)),
            (_, Value::Choice(at)) => json!(at),
        }
    }

    pub fn from_json(&self, value: &Json) -> Result<Value> {
        Ok(match self.kind {
            Kind::Flag(_) | Kind::Switch(..) => Value::On(value.as_bool().context("It is on or off: true or false.")?),
            Kind::Level(..) => {
                let percent = value.as_f64().context("It is a number from 0 to 100.")?;
                ensure!((0.0..=100.0).contains(&percent), "It is a number from 0 to 100.");
                Value::Level(percent as f32 / 100.0)
            }
            Kind::Choice(options, ..) => {
                let asked = value.as_str().unwrap_or_default();
                let at = options.iter().position(|option| option.eq_ignore_ascii_case(asked));
                Value::Choice(at.with_context(|| format!("It is one of: {}.", options.join(", ")))?)
            }
        })
    }
}

/// Every setting there is, with its page.
pub fn all() -> impl Iterator<Item = (Page, &'static Setting)> {
    Page::ALL
        .into_iter()
        .flat_map(|page| pages::groups(page).iter().flat_map(move |group| group.settings.iter().map(move |s| (page, s))))
}

pub fn find(id: &str) -> Option<&'static Setting> {
    all().map(|(_, setting)| setting).find(|setting| setting.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_labels_name_one_setting_each() {
        let mut ids: Vec<_> = all().map(|(_, s)| s.id).collect();
        let mut labels: Vec<_> = all().map(|(page, s)| (format!("{page:?}"), s.label)).collect();
        let count = ids.len();
        ids.sort_unstable();
        ids.dedup();
        labels.sort_unstable();
        labels.dedup();
        assert_eq!((ids.len(), labels.len()), (count, count));
    }

    #[test]
    fn an_agent_writes_a_setting_the_way_it_reads_it() {
        for (_, setting) in all() {
            let values = match setting.kind {
                Kind::Flag(_) | Kind::Switch(..) => vec![Value::On(true), Value::On(false)],
                Kind::Level(..) => vec![Value::Level(0.0), Value::Level(0.25), Value::Level(1.0)],
                Kind::Choice(options, ..) => (0..options.len()).map(Value::Choice).collect(),
            };
            for value in values {
                assert_eq!(setting.from_json(&setting.to_json(value)).unwrap(), value, "{}", setting.id);
            }
            assert!(setting.from_json(&json!({"not": "a value"})).is_err(), "{}", setting.id);
        }
    }
}
