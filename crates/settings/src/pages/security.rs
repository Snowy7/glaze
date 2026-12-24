//! A read-only snapshot. Windows owns all fixes and any elevation they require.
use crate::{app::App, reg::{self, Hive}, ui};
use glaze_app::glaze_ui::{el::{text, token}, icons::{Icon, IconPath}};
use serde::Serialize;
use windows::{
    Win32::{Foundation::S_OK, System::{
        Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoSetProxyBlanket, EOAC_NONE,
            RPC_C_AUTHN_LEVEL_PKT_PRIVACY, RPC_C_IMP_LEVEL_IMPERSONATE},
        Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE},
        SecurityCenter::*,
        Variant::VARIANT,
        Wmi::{IWbemLocator, WBEM_FLAG_FORWARD_ONLY, WBEM_FLAG_RETURN_IMMEDIATELY, WbemLocator},
    }},
    core::{BSTR, HRESULT, w},
};

pub const TITLE: &str = "Security";
pub const SHIELD: Icon = Icon::Path(&IconPath {
    name: "security",
    d: "M12 2 4 5v6c0 5 3 8 8 11 5-3 8-6 8-11V5L12 2Z M9 12l2 2 4-5",
});

#[derive(Serialize)]
pub struct Check {
    pub name: &'static str,
    pub status: &'static str,
    pub page: &'static str,
}

fn health(provider: WSC_SECURITY_PROVIDER) -> &'static str {
    // The generated Result<()> erases S_FALSE. A stopped Security Center returns
    // S_FALSE with POOR, which says nothing about the provider's actual health.
    #[link(name = "wscapi")]
    unsafe extern "system" {
        fn WscGetSecurityProviderHealth(provider: u32, health: *mut WSC_SECURITY_PROVIDER_HEALTH) -> HRESULT;
    }
    let mut status = WSC_SECURITY_PROVIDER_HEALTH_NOTMONITORED;
    // SAFETY: one documented provider and a writable health value.
    let result = unsafe { WscGetSecurityProviderHealth(provider.0 as u32, &mut status) };
    report(result, status)
}

fn report(result: HRESULT, status: WSC_SECURITY_PROVIDER_HEALTH) -> &'static str {
    match (result, status) {
        (S_OK, WSC_SECURITY_PROVIDER_HEALTH_GOOD) => "OK",
        (S_OK, WSC_SECURITY_PROVIDER_HEALTH_POOR) => "Needs attention",
        (S_OK, WSC_SECURITY_PROVIDER_HEALTH_SNOOZE) => "Paused",
        _ => "Unknown",
    }
}

/// Win32_EncryptableVolume reports protection separately from encryption progress.
/// The namespace can require administrator rights. Never prompt to read it.
fn protection() -> Option<u32> {
    let drive = std::env::var("SystemDrive").ok()?;
    if drive.len() != 2 || !drive.ends_with(':') || !drive.as_bytes()[0].is_ascii_alphabetic() {
        return None;
    }
    let query = format!("SELECT ProtectionStatus FROM Win32_EncryptableVolume WHERE DriveLetter='{drive}'");
    // SAFETY: local WMI query on the worker's COM apartment with owned inputs and outputs.
    unsafe {
        let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).ok()?;
        let empty = BSTR::new();
        let service = locator.ConnectServer(
            &BSTR::from(r"ROOT\CIMV2\Security\MicrosoftVolumeEncryption"), &empty, &empty, &empty, 0, &empty, None,
        ).ok()?;
        CoSetProxyBlanket(&service, RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE, None,
            RPC_C_AUTHN_LEVEL_PKT_PRIVACY, RPC_C_IMP_LEVEL_IMPERSONATE, None, EOAC_NONE).ok()?;
        let results = service.ExecQuery(&BSTR::from("WQL"), &BSTR::from(query),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY, None).ok()?;
        let mut objects = [None];
        results.Next(1500, &mut objects, &mut 0).ok().ok()?;
        let mut value = VARIANT::default();
        objects[0].as_ref()?.Get(w!("ProtectionStatus"), 0, &mut value, None, None).ok()?;
        value.to_string().parse().ok()
    }
}

pub fn read() -> [Check; 5] {
    let boot = reg::number(Hive::Machine, r"SYSTEM\CurrentControlSet\Control\SecureBoot\State", "UEFISecureBootEnabled");
    let enabled = |value| match value { Some(1) => "On", Some(0) => "Off", _ => "Unknown" };
    [
        Check { name: "Antivirus", status: health(WSC_SECURITY_PROVIDER_ANTIVIRUS), page: "windowsdefender://threat" },
        Check { name: "Firewall", status: health(WSC_SECURITY_PROVIDER_FIREWALL), page: "windowsdefender://network" },
        Check { name: "BitLocker protection on the Windows drive", status: enabled(protection()), page: "ms-settings:deviceencryption" },
        Check { name: "Secure Boot", status: enabled(boot), page: "windowsdefender://devicesecurity" },
        Check { name: "Windows Update settings", status: health(WSC_SECURITY_PROVIDER_AUTOUPDATE_SETTINGS), page: "ms-settings:windowsupdate" },
    ]
}

pub fn load(app: &mut App) {
    app.read("security", read, |app, checks| app.state.security = Some(checks));
}

pub fn view(app: &App) -> Vec<ui::V> {
    let Some(checks) = &app.state.security else { return vec![ui::waiting("Checking protection…")] };
    let rows = checks.iter().map(|check| {
        let page = check.page;
        let status = text(check.status).color(token::SECONDARY);
        let open = ui::button("Open in Windows", move |app| {
            app.window.modal(move |owner| ui::shell_open(owner, page, ""));
        }).key(ui::control(check.name));
        ui::Row::new(check.name).end(app, ui::buttons([status, open]))
    });
    ui::group("", rows).into_iter().chain([ui::buttons([ui::button("Refresh", App::load)])]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::S_FALSE;

    #[test]
    fn offline_security_center_is_not_a_provider_warning() {
        assert_eq!(report(S_FALSE, WSC_SECURITY_PROVIDER_HEALTH_POOR), "Unknown");
        assert_eq!(report(S_OK, WSC_SECURITY_PROVIDER_HEALTH_NOTMONITORED), "Unknown");
        assert_eq!(report(S_OK, WSC_SECURITY_PROVIDER_HEALTH_POOR), "Needs attention");
    }
}
