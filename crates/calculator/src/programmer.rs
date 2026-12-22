use anyhow::{Context, Result, bail, ensure};

pub fn mask(width: u32) -> u64 {
    u64::MAX >> (64 - width)
}
pub fn digits(n: u64, base: u32) -> String {
    match base {
        2 => format!("{n:b}"),
        8 => format!("{n:o}"),
        16 => format!("{n:X}"),
        _ => n.to_string(),
    }
}

pub fn evaluate(input: &str, base: u32, width: u32) -> Result<u64> {
    ensure!(input.len() <= 256, "Shorten the expression");
    let mask = mask(width);
    let s = input
        .to_ascii_lowercase()
        .replace("xor", "^")
        .replace("and", "&")
        .replace("or", "|")
        .replace("not", "~")
        .replace("<<", "<")
        .replace(">>", ">")
        .replace([' ', '_'], "");
    let mut rest = s.as_str();
    let mut lhs = 0u64;
    let mut op = '+';
    loop {
        let invert = rest.starts_with('~');
        if invert {
            rest = &rest[1..]
        }
        let neg = rest.starts_with('-');
        if neg {
            rest = &rest[1..]
        }
        let mut radix = base;
        for (p, r) in [("0x", 16), ("0o", 8), ("0b", 2)] {
            if rest.starts_with(p) && (r >= base || base == 10) {
                rest = &rest[2..];
                radix = r;
                break;
            }
        }
        let end = rest
            .find(|c: char| !c.is_ascii_hexdigit())
            .unwrap_or(rest.len());
        let mut rhs = u64::from_str_radix(&rest[..end], radix).context("Check the digits")?;
        if neg {
            rhs = rhs.wrapping_neg()
        }
        if invert {
            rhs = !rhs
        }
        rhs &= mask;
        lhs = match op {
            '+' => lhs.wrapping_add(rhs),
            '-' => lhs.wrapping_sub(rhs),
            '*' => lhs.wrapping_mul(rhs),
            '/' => lhs.checked_div(rhs).context("Cannot divide by zero")?,
            '&' => lhs & rhs,
            '|' => lhs | rhs,
            '^' => lhs ^ rhs,
            '<' | '>' if rhs >= u64::from(width) => 0,
            '<' => lhs << rhs,
            '>' => lhs >> rhs,
            _ => bail!("Check the operator"),
        } & mask;
        rest = &rest[end..];
        let Some(next) = rest.chars().next() else {
            return Ok(lhs);
        };
        op = next;
        rest = &rest[next.len_utf8()..];
    }
}
#[test]
fn fixed_width() {
    assert_eq!(evaluate("FF xor 0F", 16, 8).unwrap(), 240);
    assert_eq!(evaluate("not 0 << 2", 10, 8).unwrap(), 252);
    assert_eq!(evaluate("255+1", 10, 8).unwrap(), 0);
    assert_eq!(evaluate("0xff and 7", 10, 64).unwrap(), 7);
    assert_eq!(evaluate("1 << 64", 10, 64).unwrap(), 0);
}
