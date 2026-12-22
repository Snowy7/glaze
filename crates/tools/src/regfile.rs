use crate::registry::{self as reg, Change, Key, Value};
use anyhow::{Context, Result, bail, ensure};
use std::{collections::BTreeMap, fmt::Write, path::Path};
const HEADER: &str = "Windows Registry Editor Version 5.00";
fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}
fn section(out: &mut String, path: &str, key: &Key) -> Result<()> {
    ensure!(
        !path.contains(['\n', '\r']),
        "The key name contains a line break."
    );
    write!(out, "\r\n[{path}]\r\n")?;
    for v in &key.values {
        ensure!(
            !v.name.contains(['\n', '\r']),
            "A value name contains a line break."
        );
        let name = if v.name.is_empty() {
            "@".to_string()
        } else {
            quote(&v.name)
        };
        write!(out, "{name}=")?;
        if v.ty == 1
            && let Ok(s) = reg::string(&v.data)
            && let Some(s) = s.strip_suffix('\0')
            && !s.contains(['\n', '\r', '\0'])
        {
            out.push_str(&quote(s));
        } else if v.ty == 4
            && let Ok(d) = v.data.as_slice().try_into()
        {
            write!(out, "dword:{:08x}", u32::from_le_bytes(d))?
        } else {
            if v.ty == 3 {
                out.push_str("hex:")
            } else {
                write!(out, "hex({:x}):", v.ty)?
            }
            for (i, b) in v.data.iter().enumerate() {
                if i != 0 {
                    out.push(',');
                    if i % 20 == 0 {
                        out.push_str("\\\r\n  ")
                    }
                }
                write!(out, "{b:02x}")?;
            }
        }
        out.push_str("\r\n");
    }
    Ok(())
}
pub fn export(path: &str, file: &Path) -> Result<()> {
    let mut s = format!("\u{feff}{HEADER}\r\n");
    reg::walk(path, || true, |p, k| section(&mut s, p, &k), true)?;
    std::fs::write(file, reg::wide(&s))?;
    Ok(())
}
fn quoted(s: &str) -> Result<(String, &str)> {
    let mut it = s
        .strip_prefix('"')
        .context("Expected a quoted name or value.")?
        .chars();
    let mut result = String::new();
    while let Some(c) = it.next() {
        match c {
            '"' => return Ok((result, it.as_str())),
            '\\' => {
                let c = it.next().context("Incomplete escape.")?;
                ensure!(matches!(c, '"' | '\\'), "Unknown escape.");
                result.push(c)
            }
            _ => result.push(c),
        }
    }
    bail!("Missing closing quote.")
}
type Section = (String, bool, Vec<(String, Option<Value>)>);
fn parse(bytes: &[u8]) -> Result<Vec<Section>> {
    let src = if let Some(raw) = bytes.strip_prefix(&[255, 254]) {
        reg::string(raw)?
    } else {
        std::str::from_utf8(bytes)?
            .trim_start_matches('\u{feff}')
            .into()
    };
    let mut lines = src.lines();
    ensure!(
        matches!(lines.next().map(str::trim), Some(HEADER | "REGEDIT4")),
        "Choose a Windows registry export."
    );
    let mut out: Vec<Section> = vec![];
    while let Some(raw) = lines.next() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with([';', '#']) {
            continue;
        }
        if let Some(path) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let delete = path.starts_with('-');
            let path = reg::canonical(path.strip_prefix('-').unwrap_or(path))?;
            out.push((path, delete, vec![]));
            continue;
        }
        let (_, delete, values) = out.last_mut().context("A key must come first.")?;
        ensure!(!*delete, "Unexpected value after a deleted key.");
        let (name, rest) = if let Some(rest) = line.strip_prefix('@') {
            (String::new(), rest)
        } else {
            quoted(line)?
        };
        let s = rest
            .trim_start()
            .strip_prefix('=')
            .context("Missing equals sign.")?
            .trim();
        let v = if s == "-" {
            None
        } else if s.starts_with('"') {
            let (text, tail) = quoted(s)?;
            ensure!(tail.is_empty(), "Unexpected text after a string.");
            Some(Value::parse(name.clone(), 1, &text)?)
        } else if let Some(d) = s.strip_prefix("dword:") {
            Some(Value::parse(name.clone(), 4, &format!("0x{d}"))?)
        } else {
            let (t, data) = s.split_once(':').context("Unknown registry data.")?;
            let ty = if t == "hex" {
                3
            } else {
                u32::from_str_radix(
                    t.strip_prefix("hex(")
                        .and_then(|s| s.strip_suffix(')'))
                        .context("Invalid registry type.")?,
                    16,
                )?
            };
            let mut data = data.to_string();
            while data.ends_with('\\') {
                data.pop();
                data.push_str(lines.next().context("Missing continuation.")?.trim())
            }
            Some(Value {
                name: name.clone(),
                ty,
                data: Value::parse(String::new(), 3, &data)?.data,
            })
        };
        values.push((name, v));
    }
    ensure!(!out.is_empty(), "This file contains no keys.");
    Ok(out)
}
pub fn import(file: &Path) -> Result<Vec<Change>> {
    let sections = parse(&std::fs::read(file)?)?;
    let mut changes = vec![];
    let mut known = BTreeMap::new();
    for (path, delete, values) in sections {
        if delete {
            changes.extend(reg::remove(&path)?);
            continue;
        }
        let mut current = String::new();
        for part in path.split('\\') {
            if !current.is_empty() {
                current.push('\\')
            }
            current.push_str(part);
            if known.contains_key(&current) {
                continue;
            }
            let key = match reg::read(&current) {
                Ok(k) => k,
                Err(e)
                    if e.downcast_ref::<windows::core::Error>().is_some_and(|e| {
                        e.code() == windows::Win32::Foundation::ERROR_FILE_NOT_FOUND.to_hresult()
                    }) =>
                {
                    changes.push(Change::Create(current.clone()));
                    Key::default()
                }
                Err(e) => return Err(e),
            };
            known.insert(current.clone(), key.values);
        }
        let old = known.get_mut(&path).context("Invalid key.")?;
        for (name, after) in values {
            let before = old
                .iter()
                .position(|v| v.name.eq_ignore_ascii_case(&name))
                .map(|i| old.swap_remove(i));
            old.extend(after.clone());
            if before != after {
                changes.push(Change::Set(path.clone(), name, before, after))
            }
        }
    }
    Ok(changes)
}
#[test]
fn windows_round_trip() -> Result<()> {
    let mut key = Key::default();
    for (ty, data) in [
        (1, r#"آ "quoted" \ "#),
        (2, "%PATH%"),
        (7, "one\ntwo"),
        (4, "0xffffffff"),
        (11, "9999999999"),
        (3, ""),
        (8, "01 af 42"),
    ] {
        key.values
            .push(Value::parse(format!("a\"\\{ty}"), ty, data)?)
    }
    key.values.push(Value {
        name: String::new(),
        ty: 3,
        data: (0..250).collect(),
    });
    let mut s = format!("\u{feff}{HEADER}\r\n");
    section(&mut s, r"HKEY_CURRENT_USER\Test", &key)?;
    let got = parse(&reg::wide(&s))?;
    assert_eq!(
        got[0]
            .2
            .iter()
            .filter_map(|(_, v)| v.clone())
            .collect::<Vec<_>>(),
        key.values
    );
    assert!(parse(b"REGEDIT4\n[HKCU\\Test]\n@=hex:0z").is_err());
    Ok(())
}
