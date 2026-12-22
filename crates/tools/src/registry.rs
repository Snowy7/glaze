//! Keep bytes intact, including unknown registry types and malformed strings.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::ptr::null_mut;
use windows::{
    Win32::{
        Foundation::*,
        Storage::FileSystem::{CommitTransaction, CreateTransaction},
        System::Registry::*,
    },
    core::{HSTRING, PWSTR},
};

pub const ROOTS: [(&str, &str, HKEY); 5] = [
    ("HKCU", "HKEY_CURRENT_USER", HKEY_CURRENT_USER),
    ("HKLM", "HKEY_LOCAL_MACHINE", HKEY_LOCAL_MACHINE),
    ("HKCR", "HKEY_CLASSES_ROOT", HKEY_CLASSES_ROOT),
    ("HKU", "HKEY_USERS", HKEY_USERS),
    ("HKCC", "HKEY_CURRENT_CONFIG", HKEY_CURRENT_CONFIG),
];
pub fn canonical(s: &str) -> Result<String> {
    ensure!(!s.contains('\0'), "Invalid registry path.");
    let s = s.trim().replace('/', "\\");
    let mut it = s.split('\\').filter(|p| !p.is_empty());
    let mut root = it.next().unwrap_or_default();
    if root.eq_ignore_ascii_case("Computer") {
        root = it.next().unwrap_or_default()
    }
    let mut out = ROOTS
        .iter()
        .find(|(a, b, _)| root.eq_ignore_ascii_case(a) || root.eq_ignore_ascii_case(b))
        .context("Start with a registry root such as HKCU or HKLM.")?
        .1
        .to_owned();
    for part in it {
        out.push('\\');
        out.push_str(part)
    }
    Ok(out)
}
fn split(path: &str) -> Result<(HKEY, &str)> {
    let (r, p) = path.split_once('\\').unwrap_or((path, ""));
    ensure!(
        !p.contains('\0') && !p.starts_with('\\') && !p.ends_with('\\') && !p.contains("\\\\"),
        "Invalid key."
    );
    Ok((
        ROOTS
            .iter()
            .find(|(_, n, _)| *n == r)
            .context("Unknown registry root.")?
            .2,
        p,
    ))
}
pub fn child(path: &str, name: &str) -> Result<String> {
    ensure!(
        !name.is_empty() && !name.contains(['\\', '\0', '/']) && name.trim() == name,
        "Enter a single key name."
    );
    Ok(format!("{path}\\{name}"))
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Value {
    pub name: String,
    pub ty: u32,
    pub data: Vec<u8>,
}
pub const TYPES: [(u32, &str); 6] = [
    (1, "String"),
    (2, "Expandable"),
    (7, "Multi-string"),
    (4, "DWORD"),
    (11, "QWORD"),
    (3, "Binary"),
];
pub fn wide(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(u16::to_le_bytes).collect()
}
pub fn string(bytes: &[u8]) -> Result<String> {
    ensure!(bytes.len().is_multiple_of(2), "Incomplete Unicode text.");
    Ok(String::from_utf16(
        &bytes
            .chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect::<Vec<_>>(),
    )?)
}
impl Value {
    pub fn kind(&self) -> String {
        TYPES
            .iter()
            .find(|t| t.0 == self.ty)
            .map(|t| t.1.into())
            .unwrap_or_else(|| format!("Hex ({:x})", self.ty))
    }
    pub fn display(&self) -> String {
        match self.ty {
            1 | 2 | 7 => {
                if let Ok(s) = string(&self.data) {
                    return s.trim_end_matches('\0').replace('\0', "\n");
                }
            }
            4 => {
                if let Ok(b) = self.data.as_slice().try_into() {
                    return u32::from_le_bytes(b).to_string();
                }
            }
            11 => {
                if let Ok(b) = self.data.as_slice().try_into() {
                    return u64::from_le_bytes(b).to_string();
                }
            }
            _ => {}
        }
        self.data
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
    pub fn parse(name: String, ty: u32, s: &str) -> Result<Self> {
        ensure!(!name.contains('\0'), "Invalid name.");
        let num = || {
            let s = s.trim();
            match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
                Some(h) => u64::from_str_radix(h, 16),
                None => s.parse(),
            }
            .context("Enter a number or use 0x before hexadecimal digits.")
        };
        let data = match ty {
            1 | 2 => wide(&format!("{s}\0")),
            7 => wide(&format!(
                "{}\0\0",
                s.replace("\r\n", "\n").replace('\n', "\0")
            )),
            4 => u32::try_from(num()?)?.to_le_bytes().to_vec(),
            11 => num()?.to_le_bytes().to_vec(),
            _ => {
                let hex = s.replace([',', ' ', '\t', '\r', '\n'], "");
                ensure!(
                    hex.is_ascii() && hex.len().is_multiple_of(2),
                    "Enter pairs of hexadecimal digits."
                );
                (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
                    .collect::<Result<Vec<_>, _>>()?
            }
        };
        Ok(Self { name, ty, data })
    }
}
#[derive(Default, Clone)]
pub struct Key {
    pub keys: Vec<String>,
    pub values: Vec<Value>,
    pub admin: bool,
}
struct Open(HKEY);
impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: this handle belongs to the wrapper.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}
fn open(path: &str, access: REG_SAM_FLAGS, tx: Option<HANDLE>) -> Result<Open> {
    let (root, p) = split(path)?;
    let mut key = HKEY::default();
    // SAFETY: borrowed path and writable result live throughout this call.
    unsafe {
        if let Some(tx) = tx {
            RegOpenKeyTransactedW(root, &HSTRING::from(p), None, access, &mut key, tx, None)
        } else {
            RegOpenKeyExW(root, &HSTRING::from(p), None, access, &mut key)
        }
    }
    .ok()?;
    Ok(Open(key))
}
fn contents(key: &Open, keys_only: bool) -> Result<Key> {
    let mut out = Key::default();
    let mut name = vec![0u16; 16385];
    // SAFETY: each call gets the actual capacity of both buffers. Retry oversized values.
    unsafe {
        loop {
            let mut len = name.len() as u32;
            let result = RegEnumKeyExW(
                key.0,
                out.keys.len() as _,
                Some(PWSTR(name.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            );
            if result == ERROR_NO_MORE_ITEMS {
                break;
            }
            result.ok()?;
            out.keys.push(String::from_utf16(&name[..len as usize])?);
        }
        out.keys.sort_by_cached_key(|k| k.to_lowercase());
        if keys_only {
            return Ok(out);
        }
        let mut data = vec![0u8; 1024];
        loop {
            let (mut len, mut bytes, mut ty) = (name.len() as u32, data.len() as u32, 0);
            let result = RegEnumValueW(
                key.0,
                out.values.len() as _,
                Some(PWSTR(name.as_mut_ptr())),
                &mut len,
                None,
                Some(&mut ty),
                Some(data.as_mut_ptr()),
                Some(&mut bytes),
            );
            if result == ERROR_NO_MORE_ITEMS {
                break;
            }
            if result == ERROR_MORE_DATA && bytes as usize > data.len() {
                data.resize(bytes as _, 0);
                continue;
            }
            result.ok()?;
            out.values.push(Value {
                name: String::from_utf16(&name[..len as usize])?,
                ty,
                data: data[..bytes as usize].to_vec(),
            });
        }
    }
    out.values.sort_by_cached_key(|v| v.name.to_lowercase());
    Ok(out)
}
pub fn keys(path: &str) -> Result<Vec<String>> {
    Ok(contents(&open(path, KEY_ENUMERATE_SUB_KEYS, None)?, true)?.keys)
}
pub fn read(path: &str) -> Result<Key> {
    let mut key = contents(
        &open(path, KEY_QUERY_VALUE | KEY_ENUMERATE_SUB_KEYS, None)?,
        false,
    )?;
    key.admin = open(path, KEY_SET_VALUE, None).is_err();
    Ok(key)
}
pub fn walk(
    root: &str,
    mut keep: impl FnMut() -> bool,
    mut visit: impl FnMut(&str, Key) -> Result<()>,
    strict: bool,
) -> Result<usize> {
    let mut pending = vec![root.to_owned()];
    let mut skipped = 0;
    while let Some(path) = pending.pop() {
        if !keep() {
            break;
        }
        match open(&path, KEY_QUERY_VALUE | KEY_ENUMERATE_SUB_KEYS, None)
            .and_then(|k| contents(&k, false))
        {
            Ok(k) => {
                pending.extend(k.keys.iter().rev().map(|n| format!("{path}\\{n}")));
                visit(&path, k)?
            }
            Err(_) if !strict && path != root => skipped += 1,
            Err(e) => return Err(e.context(path)),
        }
    }
    Ok(skipped)
}

// Changes carry preconditions. A failed import or a stale undo must leave no partial edits.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Change {
    Set(String, String, Option<Value>, Option<Value>),
    Create(String),
    RemoveEmpty(String),
    Rename(String, String),
}
impl Change {
    pub fn inverse(&self) -> Self {
        match self {
            Self::Set(k, n, a, b) => Self::Set(k.clone(), n.clone(), b.clone(), a.clone()),
            Self::Create(k) => Self::RemoveEmpty(k.clone()),
            Self::RemoveEmpty(k) => Self::Create(k.clone()),
            Self::Rename(a, b) => Self::Rename(b.clone(), a.clone()),
        }
    }
}
pub fn undo(plan: &[Change]) -> Vec<Change> {
    plan.iter().rev().map(Change::inverse).collect()
}
pub fn remove(path: &str) -> Result<Vec<Change>> {
    ensure!(path.contains('\\'), "Windows keeps this root.");
    let mut plan = vec![];
    walk(
        path,
        || true,
        |p, k| {
            plan.push(Change::Create(p.into()));
            for v in k.values {
                plan.push(Change::Set(p.into(), v.name.clone(), None, Some(v)))
            }
            Ok(())
        },
        true,
    )?;
    Ok(undo(&plan))
}
fn check_value(key: &Open, name: &str, expected: &Option<Value>) -> Result<()> {
    let mut data = vec![0; expected.as_ref().map_or(1, |v| v.data.len().max(1))];
    let mut n = data.len() as u32;
    let mut ty = REG_VALUE_TYPE::default();
    // SAFETY: output length is bounded by the actual allocation.
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            &HSTRING::from(name),
            None,
            Some(&mut ty),
            Some(data.as_mut_ptr()),
            Some(&mut n),
        )
    };
    if status != ERROR_MORE_DATA && status != ERROR_FILE_NOT_FOUND {
        status.ok()?
    }
    ensure!(
        match expected {
            None => status == ERROR_FILE_NOT_FOUND,
            Some(v) => status == ERROR_SUCCESS && ty.0 == v.ty && v.data == data[..n as usize],
        },
        "The value changed. Refresh before editing."
    );
    Ok(())
}
pub fn execute(plan: &[Change]) -> Result<()> {
    if let [Change::Rename(from, to)] = plan {
        let (parent, _) = from.rsplit_once('\\').context("Choose a child key.")?;
        let (other, name) = to.rsplit_once('\\').context("Choose a child key.")?;
        ensure!(
            parent == other && child(parent, name)? == *to,
            "Choose a name in the same key."
        );
        let (root, p) = split(from)?;
        // SAFETY: Windows renames a single existing key, refusing collisions.
        unsafe { RegRenameKey(root, &HSTRING::from(p), &HSTRING::from(name)).ok()? }
        return Ok(());
    }
    // SAFETY: no optional security attributes, transaction ID or description. Owned closes on all exits, rolling back if uncommitted.
    let tx = unsafe {
        windows::core::Owned::new(CreateTransaction(null_mut(), null_mut(), 0, 0, 0, 0, None)?)
    };
    for c in plan {
        // SAFETY: all handles stay open for each call. Buffers and strings are borrowed only for the call.
        unsafe {
            match c {
                Change::Set(path, name, before, after) => {
                    ensure!(
                        !name.contains('\0')
                            && after
                                .as_ref()
                                .is_none_or(|v| v.name.eq_ignore_ascii_case(name)),
                        "Invalid value name."
                    );
                    let key = open(path, KEY_QUERY_VALUE | KEY_SET_VALUE, Some(*tx))?;
                    check_value(&key, name, before)?;
                    let name = HSTRING::from(name);
                    if let Some(v) = after {
                        RegSetValueExW(key.0, &name, None, REG_VALUE_TYPE(v.ty), Some(&v.data))
                            .ok()?
                    } else {
                        RegDeleteValueW(key.0, &name).ok()?
                    }
                }
                Change::Create(path) => {
                    let (parent, n) = path.rsplit_once('\\').context("Choose a child key.")?;
                    child(parent, n)?;
                    let key = open(parent, KEY_CREATE_SUB_KEY, Some(*tx))?;
                    let mut out = HKEY::default();
                    let mut disp = REG_CREATE_KEY_DISPOSITION::default();
                    RegCreateKeyTransactedW(
                        key.0,
                        &HSTRING::from(n),
                        None,
                        None,
                        REG_OPTION_NON_VOLATILE,
                        KEY_QUERY_VALUE,
                        None,
                        &mut out,
                        Some(&mut disp),
                        *tx,
                        None,
                    )
                    .ok()?;
                    drop(Open(out));
                    ensure!(disp == REG_CREATED_NEW_KEY, "That key already exists.");
                }
                Change::RemoveEmpty(path) => {
                    let (root, p) = split(path)?;
                    ensure!(!p.is_empty(), "Choose a child key.");
                    let key = open(path, KEY_QUERY_VALUE | KEY_ENUMERATE_SUB_KEYS, Some(*tx))?;
                    let k = contents(&key, false)?;
                    ensure!(
                        k.keys.is_empty() && k.values.is_empty(),
                        "This key changed. Refresh to see what is new."
                    );
                    drop(key);
                    RegDeleteKeyTransactedW(root, &HSTRING::from(p), 0, None, *tx, None).ok()?;
                }
                Change::Rename(..) => bail!("Rename one key at a time."),
            }
        }
    }
    // SAFETY: the transaction is still open and every operation succeeded.
    unsafe { CommitTransaction(*tx)? }
    Ok(())
}
#[test]
fn spelling_types_and_undo() -> Result<()> {
    for s in [
        r"Computer\HKEY_CURRENT_USER\Software",
        r"hkcu\\Software\",
        "HKCU/Software",
    ] {
        assert_eq!(canonical(s)?, r"HKEY_CURRENT_USER\Software")
    }
    assert!(canonical("HKX").is_err());
    let a = Value::parse("n".into(), 4, "0xff")?;
    assert_eq!(a.display(), "255");
    let b = Value::parse("n".into(), 11, "18446744073709551615")?;
    let plan = vec![
        Change::Create("k".into()),
        Change::Set("k".into(), "n".into(), Some(a.clone()), Some(b.clone())),
    ];
    assert_eq!(
        undo(&plan),
        vec![
            Change::Set("k".into(), "n".into(), Some(b), Some(a)),
            Change::RemoveEmpty("k".into())
        ]
    );
    assert_eq!(undo(&undo(&plan)), plan);
    Ok(())
}
