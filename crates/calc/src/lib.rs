//! Sums (`2 + 2 * 5`, `sqrt(144)`, `80 + 12%`, `15% of 240`, `20% off 90`), numbers in other bases
//! (`255 in hex`) and units (`100 km to mi`, `5 ft 10 in to cm`), worked out in microseconds.

pub mod currency;
/// What was asked on one side, what it comes to on the other.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    pub from: String,
    pub from_note: String,
    pub value: String,
    pub note: String,
    /// What copying takes: the number without its unit.
    pub copy: String,
}

impl Answer {
    pub fn new(
        from: impl Into<String>,
        from_note: impl Into<String>,
        value: impl Into<String>,
        note: impl Into<String>,
    ) -> Self {
        let value = value.into();
        Self {
            from: from.into(),
            from_note: from_note.into(),
            copy: value.clone(),
            value,
            note: note.into(),
        }
    }

    pub fn copy(mut self, copy: impl Into<String>) -> Self {
        self.copy = copy.into();
        self
    }
}

// ---- Units -----------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Of {
    Length,
    Mass,
    Data,
    Rate,
    Time,
    Speed,
    Area,
    Volume,
    Energy,
    Power,
    Pressure,
    Angle,
    /// Worked out by its own rule; `size` tells Celsius, Fahrenheit and Kelvin apart.
    Temperature,
}

struct Unit {
    of: Of,
    symbol: &'static str,
    /// Its name for more than one, and what else people type.
    name: &'static str,
    also: &'static str,
    /// How much of the kind's base unit it is.
    size: f64,
}

const fn unit(
    of: Of,
    symbol: &'static str,
    name: &'static str,
    also: &'static str,
    size: f64,
) -> Unit {
    Unit {
        of,
        symbol,
        name,
        also,
        size,
    }
}

#[rustfmt::skip]
const UNITS: &[Unit] = &[
    unit(Of::Length, "nm", "Nanometers", "nanometres", 1e-9),
    unit(Of::Length, "µm", "Micrometers", "um microns micrometres", 1e-6),
    unit(Of::Length, "mm", "Millimeters", "millimetres", 0.001),
    unit(Of::Length, "cm", "Centimeters", "centimetres", 0.01),
    unit(Of::Length, "m", "Meters", "metres", 1.0),
    unit(Of::Length, "km", "Kilometers", "kilometres", 1000.0),
    unit(Of::Length, "in", "Inches", "inch \"", 0.0254),
    unit(Of::Length, "ft", "Feet", "foot '", 0.3048),
    unit(Of::Length, "yd", "Yards", "", 0.9144),
    unit(Of::Length, "mi", "Miles", "", 1609.344),
    unit(Of::Length, "nmi", "Nautical miles", "", 1852.0),
    unit(Of::Mass, "mg", "Milligrams", "", 1e-6),
    unit(Of::Mass, "g", "Grams", "", 0.001),
    unit(Of::Mass, "kg", "Kilograms", "kilos", 1.0),
    unit(Of::Mass, "t", "Tonnes", "tons", 1000.0),
    unit(Of::Mass, "oz", "Ounces", "", 0.028_349_523_125),
    unit(Of::Mass, "lb", "Pounds", "lbs", 0.453_592_37),
    unit(Of::Mass, "st", "Stone", "stones", 6.350_293_18),
    // Thousands for KB, 1,024s for KiB.
    unit(Of::Data, "B", "Bytes", "", 1.0),
    unit(Of::Data, "KB", "Kilobytes", "", 1e3),
    unit(Of::Data, "MB", "Megabytes", "", 1e6),
    unit(Of::Data, "GB", "Gigabytes", "", 1e9),
    unit(Of::Data, "TB", "Terabytes", "", 1e12),
    unit(Of::Data, "PB", "Petabytes", "", 1e15),
    unit(Of::Data, "KiB", "Kibibytes", "", 1024.0),
    unit(Of::Data, "MiB", "Mebibytes", "", 1_048_576.0),
    unit(Of::Data, "GiB", "Gibibytes", "", 1_073_741_824.0),
    unit(Of::Data, "TiB", "Tebibytes", "", 1_099_511_627_776.0),
    unit(Of::Rate, "kbps", "Kilobits a second", "kbit/s kb/s", 1e3),
    unit(Of::Rate, "Mbps", "Megabits a second", "mbit/s", 1e6),
    unit(Of::Rate, "Gbps", "Gigabits a second", "gbit/s", 1e9),
    unit(Of::Rate, "MB/s", "Megabytes a second", "", 8e6),
    unit(Of::Rate, "GB/s", "Gigabytes a second", "", 8e9),
    unit(Of::Time, "ms", "Milliseconds", "", 0.001),
    unit(Of::Time, "s", "Seconds", "sec secs", 1.0),
    unit(Of::Time, "min", "Minutes", "mins", 60.0),
    unit(Of::Time, "h", "Hours", "hr hrs", 3600.0),
    unit(Of::Time, "d", "Days", "", 86_400.0),
    unit(Of::Time, "wk", "Weeks", "", 604_800.0),
    unit(Of::Time, "mo", "Months", "", 2_629_746.0),
    unit(Of::Time, "yr", "Years", "y", 31_556_952.0),
    unit(Of::Speed, "m/s", "Meters a second", "mps", 1.0),
    unit(Of::Speed, "km/h", "Kilometers an hour", "kph kmh", 1.0 / 3.6),
    unit(Of::Speed, "mph", "Miles an hour", "mi/h", 0.447_04),
    unit(Of::Speed, "kn", "Knots", "kt", 0.514_444),
    unit(Of::Area, "cm²", "Square centimeters", "cm2 sqcm", 1e-4),
    unit(Of::Area, "m²", "Square meters", "m2 sqm", 1.0),
    unit(Of::Area, "ha", "Hectares", "", 1e4),
    unit(Of::Area, "km²", "Square kilometers", "km2 sqkm", 1e6),
    unit(Of::Area, "ft²", "Square feet", "ft2 sqft", 0.092_903_04),
    unit(Of::Area, "ac", "Acres", "", 4_046.856_422_4),
    unit(Of::Area, "mi²", "Square miles", "mi2 sqmi", 2_589_988.110_336),
    unit(Of::Volume, "ml", "Milliliters", "millilitres", 0.001),
    unit(Of::Volume, "l", "Liters", "litres", 1.0),
    unit(Of::Volume, "m³", "Cubic meters", "m3", 1000.0),
    unit(Of::Volume, "tsp", "Teaspoons", "", 0.004_928_921_593_75),
    unit(Of::Volume, "tbsp", "Tablespoons", "", 0.014_786_764_781_25),
    unit(Of::Volume, "fl oz", "Fluid ounces", "floz", 0.029_573_529_562_5),
    unit(Of::Volume, "cup", "Cups", "", 0.236_588_236_5),
    unit(Of::Volume, "pt", "Pints", "", 0.473_176_473),
    unit(Of::Volume, "qt", "Quarts", "", 0.946_352_946),
    unit(Of::Volume, "gal", "Gallons", "", 3.785_411_784),
    unit(Of::Energy, "J", "Joules", "", 1.0),
    unit(Of::Energy, "kJ", "Kilojoules", "", 1000.0),
    unit(Of::Energy, "cal", "Small calories", "", 4.184),
    unit(Of::Energy, "kcal", "Calories", "", 4184.0),
    unit(Of::Energy, "Wh", "Watt hours", "", 3600.0),
    unit(Of::Energy, "kWh", "Kilowatt hours", "", 3.6e6),
    unit(Of::Energy, "BTU", "British thermal units", "", 1_055.055_852_62),
    unit(Of::Power, "W", "Watts", "", 1.0),
    unit(Of::Power, "kW", "Kilowatts", "", 1000.0),
    unit(Of::Power, "hp", "Horsepower", "", 745.699_871_582_27),
    unit(Of::Pressure, "Pa", "Pascals", "", 1.0),
    unit(Of::Pressure, "kPa", "Kilopascals", "", 1000.0),
    unit(Of::Pressure, "bar", "Bars", "", 1e5),
    unit(Of::Pressure, "psi", "Pounds a square inch", "", 6_894.757_293_168),
    unit(Of::Pressure, "atm", "Atmospheres", "", 101_325.0),
    unit(Of::Angle, "°", "Degrees", "deg degree", std::f64::consts::PI / 180.0),
    unit(Of::Angle, "rad", "Radians", "", 1.0),
    unit(Of::Temperature, "°C", "Celsius", "c centigrade", 0.0),
    unit(Of::Temperature, "°F", "Fahrenheit", "f", 1.0),
    unit(Of::Temperature, "K", "Kelvin", "k kelvins", 2.0),
];

pub fn symbols() -> impl Iterator<Item = &'static str> {
    UNITS.iter().map(|unit| unit.symbol)
}

pub fn compatible(symbol: &str) -> impl Iterator<Item = &'static str> {
    let of = find_unit(symbol).map(|unit| unit.of);
    UNITS
        .iter()
        .filter(move |unit| Some(unit.of) == of)
        .map(|unit| unit.symbol)
}

fn find_unit(text: &str) -> Option<&'static Unit> {
    let text = text.trim().to_lowercase();
    if text.is_empty() {
        return None;
    }
    UNITS.iter().find(|u| {
        let name = u.name.to_lowercase();
        u.symbol.to_lowercase() == text
            || name == text
            || name.strip_suffix('s') == Some(text.as_str())
            || u.also
                .split_whitespace()
                .any(|a| a == text || a.strip_suffix('s') == Some(text.as_str()))
    })
}

/// What an amount alone (`70 f`, `10 km`) turns into: the other country's unit. Letters that say
/// too little (`5 m`, `2 g`) turn into nothing.
fn partner(from: &Unit) -> Option<&'static Unit> {
    find_unit(match from.symbol {
        "°F" => "c",
        "°C" => "f",
        "cm" => "in",
        "in" | "ft" => "cm",
        "km" => "mi",
        "mi" => "km",
        "yd" => "m",
        "kg" => "lb",
        "lb" | "st" => "kg",
        "oz" => "g",
        "km/h" => "mph",
        "mph" | "kn" => "km/h",
        "m²" => "ft²",
        "ft²" => "m²",
        "ac" => "ha",
        "ha" => "ac",
        "ml" => "fl oz",
        "fl oz" | "cup" | "tbsp" | "tsp" => "ml",
        "gal" | "pt" | "qt" => "l",
        _ => return None,
    })
}

/// `<number> <unit>`, more than once for `5 ft 10 in`, then `to`, `in`, `as` or an arrow and a unit,
/// or nothing for the unit's `partner`.
pub fn units(query: &str) -> Option<Answer> {
    let lower = query.trim().to_lowercase();
    // The last one: "5 in in cm".
    let asked = [" to ", " in ", " as ", " -> ", " → ", " = "]
        .iter()
        .filter_map(|sep| lower.rfind(sep).map(|at| (at, sep)))
        .max_by_key(|(at, _)| *at);
    let (amounts, to) =
        match asked.and_then(|(at, sep)| Some((at, find_unit(&lower[at + sep.len()..])?))) {
            Some((at, to)) => (&lower[..at], Some(to)),
            None => (&lower[..], None),
        };
    let mut rest = amounts.trim();
    let (mut total, mut first, mut said) = (0.0, None, Vec::new());
    while !rest.is_empty() {
        let negative = rest.starts_with('-');
        rest = rest.trim_start_matches(['-', '+']);
        let digits = rest.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | ',' | '_')))?;
        let amount: f64 = rest[..digits].replace([',', '_'], "").parse().ok()?;
        let amount = if negative { -amount } else { amount };
        rest = rest[digits..].trim_start();
        let end = rest
            .find(|c: char| c.is_ascii_digit())
            .filter(|at| !matches!(rest[..*at].trim_end().chars().last(), Some('/' | '^')))
            .unwrap_or(rest.len());
        // "m2" ends in a digit of its own.
        let (from, end) = match find_unit(&rest[..end]) {
            Some(from) if end == rest.len() || !rest[end..].starts_with(['2', '3']) => (from, end),
            _ => {
                let word = rest.find(char::is_whitespace).unwrap_or(rest.len());
                (
                    find_unit(&rest[..word]).or_else(|| find_unit(rest))?,
                    if find_unit(&rest[..word]).is_some() {
                        word
                    } else {
                        rest.len()
                    },
                )
            }
        };
        if to.or(first).is_some_and(|other| from.of != other.of)
            || first.is_some_and(|f: &Unit| f.of == Of::Temperature)
        {
            return None;
        }
        total += if from.of == Of::Temperature {
            amount
        } else {
            amount * from.size
        };
        said.push(format!(
            "{} {}",
            grouped(&format_number(amount)),
            from.symbol
        ));
        first.get_or_insert(from);
        rest = rest[end..].trim_start();
    }
    let from = first?;
    let to = match to {
        Some(to) => to,
        None => partner(from)?,
    };
    let result = if from.of == Of::Temperature {
        let celsius = match from.symbol {
            "°C" => total,
            "°F" => (total - 32.0) * 5.0 / 9.0,
            _ => total - 273.15,
        };
        match to.symbol {
            "°C" => celsius,
            "°F" => celsius * 9.0 / 5.0 + 32.0,
            _ => celsius + 273.15,
        }
    } else {
        total / to.size
    };
    let number = format_number(result);
    result.is_finite().then(|| {
        Answer::new(
            said.join(" "),
            from.name,
            format!("{} {}", grouped(&number), to.symbol),
            to.name,
        )
        .copy(number)
    })
}

/// Digits in threes: "1,234,567.89".
pub fn grouped(number: &str) -> String {
    let (sign, rest) = number
        .strip_prefix('-')
        .map_or(("", number), |rest| ("-", rest));
    let (whole, part) = rest
        .split_once('.')
        .map_or((rest, None), |(whole, part)| (whole, Some(part)));
    let mut out = String::from(sign);
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if let Some(part) = part {
        out.push('.');
        out.push_str(part);
    }
    out
}

// ---- Numbers ---------------------------------------------------------------------------------------

/// A sum, a percentage or a number in another base.
pub fn number(query: &str) -> Option<Answer> {
    let lower = query.to_lowercase();
    if let Some(answer) = base(&lower) {
        return Some(answer);
    }
    let result = |value: f64, note: &str| {
        let text = format_number(value);
        value
            .is_finite()
            .then(|| Answer::new(query, "Question", grouped(&text), note).copy(text))
    };
    let two = |sep: &str| {
        let (a, b) = lower.split_once(sep)?;
        Some((
            eval_raw(a.trim().trim_end_matches('%'))?,
            eval_raw(b.trim())?,
        ))
    };
    if let Some((part, whole)) = two("% of ").or_else(|| two(" percent of ")) {
        return result(part / 100.0 * whole, "Result");
    }
    if let Some((part, whole)) = two("% off ").or_else(|| two(" percent off ")) {
        return result(whole - part / 100.0 * whole, "Result");
    }
    for sep in [" is what % of ", " as % of ", " as a % of "] {
        if let Some((part, whole)) = two(sep).filter(|(_, whole)| *whole != 0.0) {
            let text = format_number(part / whole * 100.0);
            return Some(Answer::new(query, "Question", format!("{text}%"), "Result").copy(text));
        }
    }
    let tokens = tokenize(query)?;
    // Plain numbers like "2026" and "-5" stay ordinary searches.
    let sum = tokens.iter().any(|t| {
        matches!(
            t,
            Token::Plus
                | Token::Minus
                | Token::Star
                | Token::Slash
                | Token::Percent
                | Token::Caret
                | Token::Ident(_)
        )
    });
    let signed = tokens.len() == 2
        && matches!(tokens[0], Token::Plus | Token::Minus)
        && matches!(tokens[1], Token::Num(_));
    let percent = tokens.len() == 2 && matches!(tokens[1], Token::Percent);
    if !sum || signed || percent {
        return None;
    }
    result(eval_raw(query)?, "Result")
}

/// `255 in hex`, `0xff`, `0b1010 to decimal`.
fn base(query: &str) -> Option<Answer> {
    let (number, to) = [" to ", " in "]
        .iter()
        .find_map(|sep| query.split_once(sep))
        .map_or((query, None), |(n, to)| (n, Some(to.trim())));
    let number = number.trim();
    let (value, from) = if let Some(digits) = number.strip_prefix("0x") {
        (i64::from_str_radix(digits, 16).ok()?, "Hexadecimal")
    } else if let Some(digits) = number.strip_prefix("0b") {
        (i64::from_str_radix(digits, 2).ok()?, "Binary")
    } else {
        to?;
        (number.replace([',', '_'], "").parse().ok()?, "Decimal")
    };
    let (text, note) = match to {
        None | Some("decimal" | "dec") => (value.to_string(), "Decimal"),
        Some("hex" | "hexadecimal") => (format!("0x{value:X}"), "Hexadecimal"),
        Some("binary" | "bin") => (format!("0b{value:b}"), "Binary"),
        Some("octal" | "oct") => (format!("0o{value:o}"), "Octal"),
        _ => return None,
    };
    Some(Answer::new(number, from, text, note))
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Num(f64),
    Variable(usize),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    LParen,
    RParen,
    Ident(String),
}

pub fn eval_raw(query: &str) -> Option<f64> {
    let tokens = tokenize(query)?;
    let mut parser = Parser {
        tokens: &tokens,
        letters: &[0.; 26],
        pos: 0,
    };
    let val = parser.expr()?;
    (parser.pos == tokens.len() && val.is_finite()).then_some(val)
}

fn tokenize(input: &str) -> Option<Vec<Token>> {
    lex(input, false)
}

/// Tokenize once for all samples. Single letters only have meaning in graph mode.
pub struct Curve(Vec<Token>);
impl Curve {
    pub fn parse(input: &str) -> Option<Self> {
        if input.len() > 128 {
            return None;
        }
        Some(Self(lex(input, true)?))
    }
    pub fn letters(&self) -> impl Iterator<Item = usize> + '_ {
        self.0.iter().filter_map(|t| {
            if let Token::Variable(i) = t {
                Some(*i)
            } else {
                None
            }
        })
    }
    pub fn at(&self, letters: &[f64; 26]) -> Option<f64> {
        let mut parser = Parser {
            tokens: &self.0,
            pos: 0,
            letters,
        };
        let n = parser.expr()?;
        (parser.pos == self.0.len() && n.is_finite()).then_some(n)
    }
}

fn lex(input: &str, graph: bool) -> Option<Vec<Token>> {
    let mut tokens = Vec::new();
    let chars: Vec<char> = input.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        match c {
            '+' => {
                tokens.push(Token::Plus);
                i += 1;
            }
            '-' | '−' => {
                tokens.push(Token::Minus);
                i += 1;
            }
            '*' | '×' => {
                tokens.push(Token::Star);
                i += 1;
            }
            '/' | '÷' => {
                tokens.push(Token::Slash);
                i += 1;
            }
            '%' => {
                tokens.push(Token::Percent);
                i += 1;
            }
            '^' => {
                tokens.push(Token::Caret);
                i += 1;
            }
            '(' => {
                tokens.push(Token::LParen);
                i += 1;
            }
            ')' => {
                tokens.push(Token::RParen);
                i += 1;
            }
            '0'..='9' | '.' => {
                let start = i;
                let mut dot = false;
                while i < chars.len() {
                    match chars[i] {
                        '0'..='9' | '_' => i += 1,
                        ',' if chars.get(i + 1).is_some_and(char::is_ascii_digit) => i += 1,
                        '.' if !dot => {
                            dot = true;
                            i += 1;
                        }
                        _ => break,
                    }
                }
                let text: String = chars[start..i]
                    .iter()
                    .filter(|&&ch| ch != '_' && ch != ',')
                    .collect();
                let value = text.parse::<f64>().ok()?;
                tokens.push(Token::Num(value));
            }
            // "3 x 4"
            'x' | 'X'
                if !graph
                    && matches!(tokens.last(), Some(Token::Num(_) | Token::RParen))
                    && chars
                        .get(i + 1)
                        .is_some_and(|c| c.is_whitespace() || c.is_ascii_digit()) =>
            {
                tokens.push(Token::Star);
                i += 1;
            }
            c if c.is_ascii_alphabetic() => {
                let start = i;
                while i < chars.len() && chars[i].is_ascii_alphabetic() {
                    i += 1;
                }
                let ident: String = chars[start..i].iter().collect();
                let lower = ident.to_ascii_lowercase();
                // Allow only known math functions and constants so ordinary words fail fast.
                match lower.as_str() {
                    _ if graph && lower.len() == 1 && lower != "e" => {
                        if matches!(tokens.last(), Some(Token::Num(_) | Token::RParen)) {
                            tokens.push(Token::Star)
                        }
                        tokens.push(Token::Variable((lower.as_bytes()[0] - b'a') as usize))
                    }
                    "pi" => tokens.push(Token::Num(std::f64::consts::PI)),
                    "e" => tokens.push(Token::Num(std::f64::consts::E)),
                    "sqrt" | "abs" | "sin" | "cos" | "tan" | "ln" | "log" | "floor" | "ceil"
                    | "round" => tokens.push(Token::Ident(lower)),
                    _ => return None,
                }
            }
            _ => return None,
        }
    }
    (!tokens.is_empty()).then_some(tokens)
}

struct Parser<'a> {
    tokens: &'a [Token],
    letters: &'a [f64; 26],
    pos: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn next(&mut self) -> Option<&Token> {
        let tok = self.tokens.get(self.pos)?;
        self.pos += 1;
        Some(tok)
    }

    fn expr(&mut self) -> Option<f64> {
        let mut left = self.term()?;
        while let Some(sign) = self.peek().and_then(|t| match t {
            Token::Plus => Some(1.0),
            Token::Minus => Some(-1.0),
            _ => None,
        }) {
            self.next();
            // "80 + 12%" adds a share of the 80.
            let share = self.percent();
            left += sign * share.map_or_else(|| self.term(), |p| Some(left * p))?;
        }
        Some(left)
    }

    /// `12%` standing alone up to the next plus, minus or end, as a fraction.
    fn percent(&mut self) -> Option<f64> {
        let [Token::Num(value), Token::Percent, rest @ ..] = &self.tokens[self.pos..] else {
            return None;
        };
        matches!(
            rest.first(),
            None | Some(Token::Plus | Token::Minus | Token::RParen)
        )
        .then(|| {
            self.pos += 2;
            value / 100.0
        })
    }

    fn term(&mut self) -> Option<f64> {
        let mut left = self.power()?;
        while let Some(tok) = self.peek() {
            match tok {
                Token::Star => {
                    self.next();
                    left *= self.power()?;
                }
                Token::Slash => {
                    self.next();
                    let rhs = self.power()?;
                    if rhs == 0.0 {
                        return None;
                    }
                    left /= rhs;
                }
                Token::Percent => {
                    self.next();
                    // A share at the end ("5 * 20%"), or the remainder of a division.
                    if !matches!(
                        self.peek(),
                        Some(Token::Num(_) | Token::LParen | Token::Ident(_))
                    ) {
                        left /= 100.0;
                        continue;
                    }
                    let rhs = self.power()?;
                    if rhs == 0.0 {
                        return None;
                    }
                    left %= rhs;
                }
                _ => break,
            }
        }
        Some(left)
    }

    fn power(&mut self) -> Option<f64> {
        let base = self.unary()?;
        if matches!(self.peek(), Some(Token::Caret)) {
            self.next();
            let exp = self.power()?;
            Some(base.powf(exp))
        } else {
            Some(base)
        }
    }

    fn unary(&mut self) -> Option<f64> {
        match self.peek() {
            Some(Token::Plus) => {
                self.next();
                self.unary()
            }
            Some(Token::Minus) => {
                self.next();
                Some(-self.unary()?)
            }
            _ => self.primary(),
        }
    }

    fn primary(&mut self) -> Option<f64> {
        match self.next()?.clone() {
            Token::Num(v) => Some(v),
            Token::Variable(i) => Some(self.letters[i]),
            Token::LParen => {
                let inner = self.expr()?;
                matches!(self.next(), Some(Token::RParen)).then_some(inner)
            }
            Token::Ident(name) => {
                if !matches!(self.next(), Some(Token::LParen)) {
                    return None;
                }
                let arg = self.expr()?;
                if !matches!(self.next(), Some(Token::RParen)) {
                    return None;
                }
                Some(match name.as_str() {
                    "sqrt" => arg.sqrt(),
                    "abs" => arg.abs(),
                    "sin" => arg.sin(),
                    "cos" => arg.cos(),
                    "tan" => arg.tan(),
                    "ln" => arg.ln(),
                    "log" => arg.log10(),
                    "floor" => arg.floor(),
                    "ceil" => arg.ceil(),
                    "round" => arg.round(),
                    _ => return None,
                })
            }
            _ => None,
        }
    }
}

/// Formats `v` cleanly: integers without `.0`, decimals trimmed to at most 4 significant places
/// without trailing zeros, and negative zero normalized to `0`.
pub fn format_number(v: f64) -> String {
    let v = if v.abs() < 1e-12 { 0.0 } else { v };
    if v.fract().abs() < 1e-9 && v.abs() < 1e15 {
        return format!("{}", v.round() as i64);
    }
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.to_owned()
}

#[test]
fn graph_letters_are_local_to_curves() {
    assert_eq!(eval_raw("3 x 4"), Some(12.));
    assert!(number("x").is_none());
    assert!(number("2026").is_none());
    let mut v = [0.; 26];
    v[0] = 2.;
    v[1] = 0.5;
    v[23] = std::f64::consts::PI;
    let curve = Curve::parse("a*sin(b*x)").unwrap();
    assert_eq!(curve.at(&v), Some(2.));
}
