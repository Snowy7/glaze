//! Registered places only. Enumerating a WSL share can start the distribution.
use glaze_ui::icons::Icon;
use std::path::Path;
use windows::{
    Storage::Provider::StorageProviderSyncRootManager,
    Win32::{System::Registry::*, UI::Shell::FOLDERID_OneDrive},
    core::{HSTRING, PWSTR, w},
};

#[derive(serde::Serialize)]
pub struct Place {
    pub name: String,
    pub path: String,
    wsl: bool,
}

impl Place {
    pub fn icon(&self) -> Icon {
        if self.wsl {
            Icon::Terminal
        } else {
            Icon::Cloud
        }
    }
}

fn distribution(name: String) -> Option<Place> {
    crate::shell::validate_name(&name).ok()?;
    Some(Place {
        path: format!(r"\\wsl.localhost\{name}\"),
        name: format!("{name} (WSL)"),
        wsl: true,
    })
}

fn distributions(places: &mut Vec<Place>) {
    let mut root = HKEY::default();
    // SAFETY: read-only access to the current user's registrations. Buffer sizes are
    // characters for RegEnumKeyExW and bytes for RegGetValueW. Close the opened key once.
    unsafe {
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Lxss"),
            None,
            KEY_READ,
            &mut root,
        )
        .is_err()
        {
            return;
        }
        for index in 0..128 {
            let mut key = [0u16; 256];
            let mut len = key.len() as u32;
            if RegEnumKeyExW(
                root,
                index,
                Some(PWSTR(key.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
            .is_err()
            {
                break;
            }
            let mut name = [0u16; 256];
            let mut bytes = size_of_val(&name) as u32;
            if RegGetValueW(
                root,
                &HSTRING::from_wide(&key[..len as usize]),
                w!("DistributionName"),
                RRF_RT_REG_SZ,
                None,
                Some(name.as_mut_ptr().cast()),
                Some(&mut bytes),
            )
            .is_ok()
                && let Some(end) = name.iter().position(|c| *c == 0)
                && let Ok(name) = String::from_utf16(&name[..end])
                && let Some(place) = distribution(name)
            {
                places.push(place);
            }
        }
        let _ = RegCloseKey(root);
    }
}

/// Called on the shell worker because Windows may need to resolve a sync provider.
pub fn registered() -> Vec<Place> {
    let mut places = Vec::new();
    let mut add = |name: String, path: String| {
        if Path::new(&path).is_absolute()
            && !path.starts_with(r"\\")
            && !places
                .iter()
                .any(|p: &Place| p.path.eq_ignore_ascii_case(&path))
        {
            places.push(Place {
                name,
                path,
                wsl: false,
            });
        }
    };
    if let Ok(roots) = StorageProviderSyncRootManager::GetCurrentSyncRoots() {
        for root in roots.into_iter().take(128) {
            let Ok(path) = root.Path().and_then(|folder| folder.Path()) else {
                continue;
            };
            let path = path.to_string_lossy();
            let name = Path::new(&path)
                .file_name()
                .and_then(|s| s.to_str())
                .map(str::to_owned)
                .or_else(|| {
                    let id = root.Id().ok()?.to_string_lossy();
                    Some(id.split('!').next()?.to_owned())
                });
            if let Some(name) = name {
                add(name, path);
            }
        }
    }
    if let Some(path) = crate::shell::known_folder(&FOLDERID_OneDrive)
        && !path.starts_with(r"\\")
        && Path::new(&path).is_dir()
    {
        add("OneDrive".into(), path);
    }
    distributions(&mut places);
    places.sort_by(|a, b| {
        a.wsl
            .cmp(&b.wsl)
            .then_with(|| crate::model::natural(&a.name, &b.name))
    });
    places
}

#[test]
fn distribution_names_are_one_share_component() {
    assert_eq!(
        distribution("My Linux".into()).unwrap().path,
        r"\\wsl.localhost\My Linux\"
    );
    for name in ["", ".", "..", r"a\share", "a/b", "c:"] {
        assert!(distribution(name.into()).is_none());
    }
}
