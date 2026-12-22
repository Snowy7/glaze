//! Answers worked out while typing: sums, units, colors, times, dates and money. Everything is
//! computed here, except that exchange rates are fetched once a day (`currency.rs`).

use super::{calc, color, currency, when};

/// What was asked on one side, what it comes to on the other.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub from: String,
    pub from_note: String,
    pub value: String,
    pub note: String,
    /// What copying takes: the number without its unit.
    pub copy: String,
    pub color: Option<[u8; 3]>,
    /// The same answer written in other ways, each with its name.
    pub others: Vec<(&'static str, String)>,
}

impl Answer {
    pub fn new(from: impl Into<String>, from_note: impl Into<String>, value: impl Into<String>, note: impl Into<String>) -> Self {
        let value = value.into();
        Self {
            from: from.into(),
            from_note: from_note.into(),
            copy: value.clone(),
            value,
            note: note.into(),
            color: None,
            others: Vec::new(),
        }
    }

    pub fn copy(mut self, copy: impl Into<String>) -> Self {
        self.copy = copy.into();
        self
    }
}

/// The answer to `query`, or `None` when it asks for nothing that can be worked out.
pub fn evaluate(query: &str, rates: Option<&currency::Rates>) -> Option<Answer> {
    let query = query.trim().trim_end_matches('=').trim_end();
    if query.is_empty() || query.len() > 160 {
        return None;
    }
    color::answer(query)
        .or_else(|| calc::units(query))
        .or_else(|| currency::answer(query, rates))
        .or_else(|| when::answer(query))
        .or_else(|| calc::number(query))
}
