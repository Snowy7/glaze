use super::answer::Answer;
pub use glaze_calc::{format_number, grouped};

impl From<glaze_calc::Answer> for Answer {
    fn from(a: glaze_calc::Answer) -> Self {
        Answer::new(a.from, a.from_note, a.value, a.note).copy(a.copy)
    }
}

pub fn units(query: &str) -> Option<Answer> {
    glaze_calc::units(query).map(Into::into)
}

pub fn number(query: &str) -> Option<Answer> {
    glaze_calc::number(query).map(Into::into)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is(query: &str, value: &str) {
        let answer = units(query).or_else(|| number(query));
        assert_eq!(answer.map(|a| a.value).as_deref(), Some(value), "{query}");
    }

    #[test]
    fn sums_handle_precedence_functions_and_percentages() {
        is("2 + 2 * 5", "12");
        is("(2 + 2) * 5", "20");
        is("2^10", "1,024");
        is("sqrt(144)", "12");
        is("3 x 4", "12");
        is("1,200 / 3", "400");
        is("17 % 5", "2");
        is("15% of 240", "36");
        is("20% off 90", "72");
        is("80 + 12%", "89.6");
        is("200 - 10% - 10%", "162");
        is("5 * 20%", "1");
        is("15 is what % of 60", "25%");
        for query in ["10 / 0", "2026", "-5", "50%", "spotify", "x"] {
            assert_eq!(number(query), None, "{query}");
        }
        assert_eq!(number("1000 * 3").unwrap().copy, "3000");
    }

    #[test]
    fn numbers_change_their_base() {
        is("255 in hex", "0xFF");
        is("0xff", "255");
        is("0b1010 to decimal", "10");
        is("10 in binary", "0b1010");
        assert_eq!(number("10 in berlin"), None);
    }

    #[test]
    fn units_convert_within_their_kind() {
        is("100 km to mi", "62.1371 mi");
        is("32 f to c", "0 °C");
        is("100c in f", "212 °F");
        is("1024 mib to gib", "1 GiB");
        is("2.5 h to min", "150 min");
        is("5 ft 10 in to cm", "177.8 cm");
        is("5 in in cm", "12.7 cm");
        is("20 m2 to sqft", "215.2782 ft²");
        is("90 km/h to mph", "55.9234 mph");
        is("2 cups in ml", "473.1765 ml");
        is("100 mbps to mb/s", "12.5 MB/s");
        assert_eq!(units("10 kg to km"), None);
        // An amount alone.
        assert_eq!(units("70 f").unwrap().copy, "21.1111");
        assert_eq!(units("5 ft 10 in").unwrap().copy, "177.8");
        assert_eq!(units("10km").unwrap().copy, "6.2137");
        for app in ["5 m", "3 d", "7 zip", "2026", "10 kg 3", "1 km 2 kg"] {
            assert_eq!(units(app), None, "{app}");
        }
        assert_eq!(units("100 km to mi").unwrap().copy, "62.1371");
    }
}
