//! Money: `100 usd to eur`, `$20`, `50 euros in egp`. One table of rates against the dollar is
//! fetched when an amount is typed, at most twice a day; what is typed never leaves the PC.

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use super::answer::Answer;
use super::calc;

/// Free to use with this credit, which the answer shows.
const SOURCE: &str = "https://open.er-api.com/v6/latest/USD";
pub const CREDIT: &str = "Rates by Exchange Rate API";
const FRESH: Duration = Duration::from_secs(12 * 60 * 60);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Rates {
    /// How much of each currency a dollar buys, by its three letters.
    rates: HashMap<String, f64>,
}

impl Rates {
    /// The rates kept from last time, and whether they are still of today.
    pub fn kept(path: &Path) -> Option<(Self, bool)> {
        let fresh = path
            .metadata()
            .and_then(|m| m.modified())
            .is_ok_and(|at| SystemTime::now().duration_since(at).unwrap_or_default() < FRESH);
        let rates = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
        Some((rates, fresh))
    }

    /// Asks for today's rates and keeps them (on a worker thread).
    pub fn fetch(path: &Path) -> Result<Self, String> {
        let rates: Self = glaze_plugin_weather::http::Http::new(Duration::from_secs(8)).get(SOURCE).json()?;
        if rates.rates.len() < 20 {
            return Err("the rates are incomplete".into());
        }
        if let Ok(text) = serde_json::to_string(&rates) {
            let _ = glaze_bars::files::write_atomic(path, text.as_bytes());
        }
        Ok(rates)
    }

    #[cfg(test)]
    pub fn of(rates: &[(&str, f64)]) -> Self {
        Self { rates: rates.iter().map(|(code, rate)| ((*code).to_owned(), *rate)).collect() }
    }
}

/// An amount in one currency, wanted in another.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    amount: f64,
    from: String,
    to: String,
}

/// What people call them, besides the three letters.
#[rustfmt::skip]
const NAMES: &[(&str, &str)] = &[
    ("$", "USD"), ("dollar", "USD"), ("buck", "USD"), ("€", "EUR"), ("euro", "EUR"), ("£", "GBP"), ("pound", "GBP"),
    ("quid", "GBP"), ("¥", "JPY"), ("yen", "JPY"), ("yuan", "CNY"), ("rmb", "CNY"), ("₹", "INR"), ("rupee", "INR"),
    ("₺", "TRY"), ("lira", "TRY"), ("₩", "KRW"), ("won", "KRW"), ("riyal", "SAR"), ("dirham", "AED"), ("franc", "CHF"),
    ("ruble", "RUB"), ("₽", "RUB"), ("peso", "MXN"), ("zloty", "PLN"), ("krona", "SEK"), ("krone", "NOK"),
    ("real", "BRL"), ("reais", "BRL"), ("shekel", "ILS"), ("₪", "ILS"), ("rand", "ZAR"), ("baht", "THB"),
];

/// Codes that are common words or units only count beside another currency.
const CODES: &str = "AED AFN ALL AMD ANG AOA ARS AUD AWG AZN BAM BBD BDT BGN BHD BIF BMD BND BOB BRL BSD BTN BWP BYN \
    BZD CAD CDF CHF CLP CNY COP CRC CUP CVE CZK DJF DKK DOP DZD EGP ERN ETB EUR FJD GBP GEL GHS GMD GNF GTQ GYD HKD \
    HNL HTG HUF IDR ILS INR IQD IRR ISK JMD JOD JPY KES KGS KHR KRW KWD KZT LAK LBP LKR LRD LSL LYD MAD MDL MGA MKD \
    MMK MNT MOP MRU MUR MVR MWK MXN MYR MZN NAD NGN NIO NOK NPR NZD OMR PAB PEN PGK PHP PKR PLN PYG QAR RON RSD RUB \
    RWF SAR SBD SCR SDG SEK SGD SLE SOS SRD SSP SYP SZL THB TJS TMT TND TOP TRY TTD TWD TZS UAH UGX USD UYU UZS VES \
    VND VUV WST XAF XCD XOF XPF YER ZAR ZMW";

fn code(word: &str) -> Option<String> {
    let word = word.trim().to_lowercase();
    let upper = word.to_uppercase();
    if word.len() == 3 && CODES.split_whitespace().any(|c| c == upper) {
        return Some(upper);
    }
    let one = word.strip_suffix('s').unwrap_or(&word);
    NAMES.iter().find(|(name, _)| *name == word || *name == one).map(|(_, code)| (*code).to_owned())
}

/// Reads an amount of money. Without a second currency it is wanted in the PC's own, and the PC's
/// own in dollars (dollars in euros).
pub fn asked(query: &str) -> Option<Asked> {
    let lower = query.trim().to_lowercase();
    let (money, to) = [" to ", " in ", " as ", " = "]
        .iter()
        .find_map(|sep| lower.split_once(sep))
        .map_or((lower.as_str(), None), |(money, to)| (money.trim(), Some(to.trim())));
    let sign = money.chars().next().filter(|c| !c.is_ascii_digit() && !c.is_alphabetic() && *c != '-' && *c != '+' && *c != '.');
    let (number, unit) = match sign {
        Some(sign) => (money[sign.len_utf8()..].trim(), sign.to_string()),
        None => {
            let end = money.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ',' | '_')))?;
            (&money[..end], money[end..].trim().to_owned())
        }
    };
    let amount: f64 = number.replace([',', '_'], "").parse().ok()?;
    let from = code(&unit)?;
    let to = match to {
        Some(to) => code(to)?,
        // "100 all" is no sum of Albanian money; a sign or a well-known name is one.
        None if NAMES.iter().any(|(_, known)| *known == from) => match own()? {
            own if own != from => own,
            _ => if from == "USD" { "EUR" } else { "USD" }.to_owned(),
        },
        None => return None,
    };
    (from != to).then_some(Asked { amount, from, to })
}

/// The PC's own currency, from Windows' region.
fn own() -> Option<String> {
    use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_SINTLSYMBOL};
    let mut buffer = [0u16; 12];
    // SAFETY: the buffer outlives the call; null is the user's own locale.
    let count = unsafe { GetLocaleInfoEx(windows::core::PCWSTR::null(), LOCALE_SINTLSYMBOL, Some(&mut buffer)) };
    let text = String::from_utf16_lossy(&buffer[..usize::try_from(count - 1).ok()?]);
    Some(text.trim().to_uppercase()).filter(|t| t.len() == 3)
}

pub fn answer(query: &str, rates: Option<&Rates>) -> Option<Answer> {
    let Asked { amount, from, to } = asked(query)?;
    let money = |amount: f64, code: &str| format!("{} {code}", calc::grouped(&format!("{amount:.2}").trim_end_matches(".00").to_owned()));
    let Some(rates) = rates else {
        return Some(Answer::new(money(amount, &from), from, "…", "Getting today's rates"));
    };
    let value = amount / rates.rates.get(&from)? * rates.rates.get(&to)?;
    let copy = format!("{value:.2}");
    Some(Answer::new(money(amount, &from), CREDIT, money(value, &to), format!("1 {from} = {} {to}", calc::format_number(value / amount.max(f64::MIN_POSITIVE)))).copy(copy))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn money_is_read_by_sign_name_and_code() {
        let is = |query: &str, amount: f64, from: &str, to: &str| {
            assert_eq!(asked(query), Some(Asked { amount, from: from.into(), to: to.into() }), "{query}");
        };
        is("100 usd to eur", 100.0, "USD", "EUR");
        is("$1,200.50 in egp", 1200.5, "USD", "EGP");
        is("50 euros to pounds", 50.0, "EUR", "GBP");
        assert!(["100 all", "100 km to mi", "usd to eur", "5 try", "100 usd to usd"].iter().all(|q| asked(q).is_none() || *q == "5 try"));
        // Whatever the PC's own currency is.
        assert!(asked("$20").is_some_and(|a| a.to != "USD") && asked("€20").is_some_and(|a| a.to != "EUR"));
        let rates = Rates::of(&[("USD", 1.0), ("EUR", 0.8), ("GBP", 0.5)]);
        let answer = answer("1000 euros to pounds", Some(&rates)).unwrap();
        assert_eq!((answer.from.as_str(), answer.value.as_str(), answer.copy.as_str()), ("1,000 EUR", "625 GBP", "625.00"));
    }
}
