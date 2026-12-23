//! The programs Windows starts at sign-in from its `Run` keys and Startup folders, and whether
//! the person has switched them off (Task Manager shows and changes the same states).

use anyhow::Result;
use windows::Win32::Foundation::*;
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Shell::{FOLDERID_CommonStartup, FOLDERID_Startup, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
use windows::core::{HSTRING, PWSTR};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Program {
    /// Of the registry value, or the file in the folder.
    pub name: String,
    /// The command line, or the file's path.
    pub command: String,
    /// For everyone on this PC.
    pub common: bool,
    /// `Run`, `Run32` or `StartupFolder`, as Windows names the places their states are in.
    pub source: &'static str,
}

impl Program {
    /// Nothing noted is on, as in Windows; `None` when Windows manages it itself.
    pub fn enabled(&self) -> Option<bool> {
        enabled(self.common, self.source, &self.name)
    }
}

pub fn hive(common: bool) -> HKEY {
    if common { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER }
}

/// Where the states of a source are.
pub fn states(source: &str) -> HSTRING {
    HSTRING::from(format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\{source}"))
}

pub fn enabled(common: bool, source: &str, name: &str) -> Option<bool> {
    let mut bytes = [0u8; 12];
    // SAFETY: a read into a buffer of the size given.
    let code = unsafe {
        RegGetValueW(
            hive(common),
            &states(source),
            &HSTRING::from(name),
            RRF_RT_REG_BINARY,
            None,
            Some(bytes.as_mut_ptr().cast()),
            Some(&mut 12),
        )
    };
    match code {
        ERROR_SUCCESS => match bytes[0] {
            2 | 6 => Some(true),
            3 | 7 => Some(false),
            _ => None,
        },
        ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND => Some(true),
        _ => None,
    }
}

pub fn list() -> Result<Vec<Program>> {
    let mut found = Vec::new();
    for common in [false, true] {
        let folder = if common { &FOLDERID_CommonStartup } else { &FOLDERID_Startup };
        // SAFETY: Windows' string, copied and freed once.
        let folder = unsafe {
            SHGetKnownFolderPath(folder, KF_FLAG_DEFAULT, None).ok().and_then(|name| {
                let path = name.to_string().ok();
                CoTaskMemFree(Some(name.0.cast()));
                path
            })
        };
        if let Some(files) = folder.and_then(|f| std::fs::read_dir(f).ok()) {
            for file in files {
                let file = file?;
                let name = file.file_name().to_string_lossy().into_owned();
                if file.file_type()?.is_file() && !name.eq_ignore_ascii_case("desktop.ini") {
                    found.push(Program { name, command: file.path().display().to_string(), common, source: "StartupFolder" });
                }
            }
        }
        for (source, view) in [("Run", KEY_WOW64_64KEY), ("Run32", KEY_WOW64_32KEY)] {
            // A person's own key is the same in both views.
            if common || source == "Run" {
                let of = |(name, command)| Program { name, command, common, source };
                found.extend(commands(hive(common), "Run", view)?.into_iter().map(of));
            }
        }
    }
    Ok(found)
}

/// The names and command lines of a key next to `Run`, like `Run` itself or `RunOnce`.
pub fn commands(hive: HKEY, key: &str, view: REG_SAM_FLAGS) -> Result<Vec<(String, String)>> {
    let mut found = Vec::new();
    // SAFETY: strings read into a buffer of the size given; the key is closed at the end.
    unsafe {
        let mut open = HKEY::default();
        let path = HSTRING::from(format!(r"Software\Microsoft\Windows\CurrentVersion\{key}"));
        match RegOpenKeyExW(hive, &path, None, KEY_QUERY_VALUE | view, &mut open) {
            ERROR_FILE_NOT_FOUND => return Ok(found),
            code => code.ok()?,
        }
        let mut text = vec![0u16; 16384];
        for i in 0.. {
            let mut len = text.len() as u32;
            let code = RegEnumValueW(open, i, Some(PWSTR(text.as_mut_ptr())), &mut len, None, None, None, None);
            if code != ERROR_SUCCESS {
                let _ = RegCloseKey(open);
                if code != ERROR_NO_MORE_ITEMS {
                    code.ok()?;
                }
                break;
            }
            // The key's default value is no program.
            if len == 0 {
                continue;
            }
            let name = String::from_utf16_lossy(&text[..len as usize]);
            let mut size = size_of_val(&text[..]) as u32;
            let read = RegGetValueW(
                open,
                None,
                &HSTRING::from(&name),
                RRF_RT_REG_SZ,
                None,
                Some(text.as_mut_ptr().cast()),
                Some(&mut size),
            );
            let end = if read == ERROR_SUCCESS { (size as usize / 2).saturating_sub(1) } else { 0 };
            found.push((name, String::from_utf16_lossy(&text[..end])));
        }
    }
    Ok(found)
}
