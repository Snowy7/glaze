//! Reading and writing registry values, for the settings Windows keeps there and nowhere else.
use anyhow::{Context, Result};
use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS},
        System::Registry::{
            HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_32KEY, REG_DWORD, REG_SAM_FLAGS, REG_SZ,
            RRF_RT_REG_DWORD, RRF_RT_REG_QWORD, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6432KEY,
            RegCloseKey, RegDeleteKeyValueW, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW,
            RegSetKeyValueW, REG_ROUTINE_FLAGS,
        },
    },
    core::{HSTRING, PWSTR},
};

/// Where a key is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hive {
    /// The person's own.
    User,
    Machine,
    /// The part of the machine's that 32-bit programs see.
    Machine32,
}
impl Hive {
    fn key(self) -> HKEY {
        if self == Self::User { HKEY_CURRENT_USER } else { HKEY_LOCAL_MACHINE }
    }
}

fn get(hive: Hive, key: &str, name: &str, kind: REG_ROUTINE_FLAGS, into: &mut [u8]) -> Option<usize> {
    let mut size = into.len() as u32;
    let view = if hive == Hive::Machine32 { RRF_SUBKEY_WOW6432KEY } else { REG_ROUTINE_FLAGS(0) };
    // SAFETY: `size` is the buffer's own, and both outlive the call.
    let done = unsafe {
        RegGetValueW(
            hive.key(),
            &HSTRING::from(key),
            &HSTRING::from(name),
            kind | view,
            None,
            Some(into.as_mut_ptr().cast()),
            Some(&mut size),
        )
    };
    (done == ERROR_SUCCESS).then_some(size as usize)
}

pub fn number(hive: Hive, key: &str, name: &str) -> Option<u32> {
    let mut value = [0; 4];
    get(hive, key, name, RRF_RT_REG_DWORD, &mut value)?;
    Some(u32::from_le_bytes(value))
}

/// A 64-bit number, such as the times Windows notes.
pub fn long(hive: Hive, key: &str, name: &str) -> Option<u64> {
    let mut value = [0; 8];
    get(hive, key, name, RRF_RT_REG_QWORD, &mut value)?;
    Some(u64::from_le_bytes(value))
}

/// Text, with `%names%` filled in.
pub fn text(hive: Hive, key: &str, name: &str) -> Option<String> {
    let mut value = vec![0; 8192];
    let size = get(hive, key, name, RRF_RT_REG_SZ, &mut value)?;
    let units: Vec<u16> = value[..size].chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
    let text = String::from_utf16_lossy(&units);
    Some(text.trim_end_matches('\0').to_owned()).filter(|text| !text.is_empty())
}

pub fn children(hive: Hive, key: &str) -> Vec<String> {
    let mut names = Vec::new();
    let view = if hive == Hive::Machine32 { KEY_WOW64_32KEY } else { REG_SAM_FLAGS(0) };
    // SAFETY: the key is opened and closed here; the buffer holds the longest name Windows allows.
    unsafe {
        let mut open = HKEY::default();
        if RegOpenKeyExW(hive.key(), &HSTRING::from(key), None, KEY_READ | view, &mut open) != ERROR_SUCCESS {
            return names;
        }
        let mut name = [0u16; 256];
        for index in 0.. {
            let mut len = name.len() as u32;
            let done = RegEnumKeyExW(open, index, Some(PWSTR(name.as_mut_ptr())), &mut len, None, None, None, None);
            if done != ERROR_SUCCESS {
                break;
            }
            names.push(String::from_utf16_lossy(&name[..len as usize]));
        }
        let _ = RegCloseKey(open);
    }
    names
}

fn set(hive: Hive, key: &str, name: &str, kind: u32, value: &[u8]) -> Result<()> {
    // SAFETY: the pointer and size are one live buffer's. Missing keys are made.
    unsafe {
        RegSetKeyValueW(
            hive.key(),
            &HSTRING::from(key),
            &HSTRING::from(name),
            kind,
            Some(value.as_ptr().cast()),
            value.len() as u32,
        )
    }
    .ok()
    .context("Windows did not save this")
}
pub fn set_number(hive: Hive, key: &str, name: &str, value: u32) -> Result<()> {
    set(hive, key, name, REG_DWORD.0, &value.to_le_bytes())
}
pub fn set_text(hive: Hive, key: &str, name: &str, value: &str) -> Result<()> {
    let units: Vec<u8> = value.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
    set(hive, key, name, REG_SZ.0, &units)
}
pub fn remove(hive: Hive, key: &str, name: &str) -> Result<()> {
    // SAFETY: a plain call; both names outlive it.
    match unsafe { RegDeleteKeyValueW(hive.key(), &HSTRING::from(key), &HSTRING::from(name)) } {
        ERROR_FILE_NOT_FOUND => Ok(()),
        done => done.ok().context("Windows did not save this"),
    }
}

/// A switch of the person's own that is one number: where it is, what stands for on and off, and
/// what it is while Windows has not written it.
#[derive(Clone, Copy)]
pub struct Flag {
    pub key: &'static str,
    pub name: &'static str,
    pub on: u32,
    pub off: u32,
    pub unset: bool,
}
impl Flag {
    /// On is 1 and off is 0.
    pub const fn new(key: &'static str, name: &'static str, unset: bool) -> Self {
        Self { key, name, on: 1, off: 0, unset }
    }
    pub fn read(self) -> bool {
        number(Hive::User, self.key, self.name).map_or(self.unset, |value| value == self.on)
    }
    pub fn write(self, on: bool) -> Result<()> {
        set_number(Hive::User, self.key, self.name, if on { self.on } else { self.off })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::{REG_OPTION_VOLATILE, RegCreateKeyExW};
    const KEY: &str = r"Software\Glaze Tests\Settings";

    #[test]
    fn values_come_back_as_they_were_written() {
        // Gone after signing out, like everything the tests of Glaze keep here.
        let mut key = HKEY::default();
        // SAFETY: the name and the handle outlive the call.
        unsafe {
            RegCreateKeyExW(HKEY_CURRENT_USER, &HSTRING::from(KEY), None, None, REG_OPTION_VOLATILE, KEY_READ, None, &mut key, None)
                .ok()
                .unwrap();
            let _ = RegCloseKey(key);
        }
        set_number(Hive::User, KEY, "n", 7).unwrap();
        set_text(Hive::User, KEY, "t", "héllo").unwrap();
        assert_eq!(number(Hive::User, KEY, "n"), Some(7));
        assert_eq!(text(Hive::User, KEY, "t").as_deref(), Some("héllo"));
        assert_eq!(number(Hive::User, KEY, "t"), None, "another kind of value");
        assert!(children(Hive::User, r"Software\Glaze Tests").contains(&"Settings".to_owned()));
        let flag = Flag::new(KEY, "f", true);
        remove(Hive::User, KEY, "f").unwrap();
        assert!(flag.read(), "what Windows has not written is as Windows has it");
        flag.write(false).unwrap();
        assert!(!flag.read());
        for name in ["n", "t", "f", "never there"] {
            remove(Hive::User, KEY, name).unwrap();
        }
    }
}
