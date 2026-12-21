//! How every Glaze surface writes hours and dates: bars, flyouts, widgets, plugins and apps.
//! One setting for all of them, so a 12-hour clock in the bar never sits over a 24-hour agenda.

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TimeConfig {
    /// 12 or 24 hours everywhere. `auto` follows Windows' regional format.
    pub hours: Hours,
    pub hijri: Hijri,
    /// Where Hijri months begin.
    pub hijri_method: HijriMethod,
    /// Days added to the calculated Hijri date, for places that go by a local moon sighting.
    pub hijri_offset: i8,
    /// First day of the week in every calendar. `auto` follows Windows' regional format.
    pub first_day: FirstDay,
    pub week_numbers: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Hours {
    #[default]
    #[serde(rename = "auto")]
    Auto,
    #[serde(rename = "12")]
    Twelve,
    #[serde(rename = "24")]
    TwentyFour,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Hijri {
    #[default]
    Off,
    /// Gregorian months with the Hijri day beside each date.
    Beside,
    /// Hijri months, with the Gregorian day beside each date.
    Primary,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum HijriMethod {
    /// Saudi Arabia's official calendar.
    #[default]
    UmmAlQura,
    /// The arithmetic calendar: a 30-year cycle with 11 leap years.
    Civil,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FirstDay {
    #[default]
    Auto,
    Saturday,
    Sunday,
    Monday,
}

impl TimeConfig {
    pub fn is_default(&self) -> bool {
        self == &Self::default()
    }

    pub(crate) fn validate(&self) -> Result<()> {
        ensure!(
            (-2..=2).contains(&self.hijri_offset),
            "time.hijri_offset must be between -2 and 2"
        );
        Ok(())
    }
}
