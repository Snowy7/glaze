/// An amount in one currency, wanted in another.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    pub amount: f64,
    pub from: String,
    pub to: String,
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
pub const CODES: &str = "AED AFN ALL AMD ANG AOA ARS AUD AWG AZN BAM BBD BDT BGN BHD BIF BMD BND BOB BRL BSD BTN BWP BYN \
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
    NAMES
        .iter()
        .find(|(name, _)| *name == word || *name == one)
        .map(|(_, code)| (*code).to_owned())
}

/// Reads an amount of money. Without a second currency it is wanted in the PC's own, and the PC's
/// own in dollars (dollars in euros).
pub fn asked(query: &str, own: impl FnOnce() -> Option<String>) -> Option<Asked> {
    let lower = query.trim().to_lowercase();
    let (money, to) = [" to ", " in ", " as ", " = "]
        .iter()
        .find_map(|sep| lower.split_once(sep))
        .map_or((lower.as_str(), None), |(money, to)| {
            (money.trim(), Some(to.trim()))
        });
    let sign = money.chars().next().filter(|c| {
        !c.is_ascii_digit() && !c.is_alphabetic() && *c != '-' && *c != '+' && *c != '.'
    });
    let (number, unit) = match sign {
        Some(sign) => (money[sign.len_utf8()..].trim(), sign.to_string()),
        None => {
            let end =
                money.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ',' | '_')))?;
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
