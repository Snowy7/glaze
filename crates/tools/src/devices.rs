use crate::app::Message;
use anyhow::{Result, ensure};
use glaze_app::Handle;
use serde::{Deserialize, Serialize};
use windows::{
    Win32::{
        Devices::{DeviceAndDriverInstallation::*, Properties::*},
        Foundation::DEVPROPKEY,
    },
    core::{HSTRING, Owned},
};

#[derive(Clone, Serialize, Default)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub maker: String,
    pub driver: String,
    pub date: String,
    pub location: String,
    pub hardware: String,
    pub code: u32,
    pub advice: &'static str,
}
pub fn problem(code: u32) -> &'static str {
    match code {
        0 => "Working normally.",
        1 => "Setup is incomplete. Install the maker’s driver.",
        2 => "The driver loader failed. Reinstall the driver.",
        3 => "There may be too little memory. Close apps and restart.",
        4 => "The driver settings have the wrong type. Reinstall the driver.",
        5 => "Windows cannot assign resources. Restart and check firmware updates.",
        6 => "Startup settings conflict. Check firmware settings.",
        7 => "A driver filter failed. Update the device software.",
        8 => "The driver loader is missing. Reinstall the driver.",
        9 => "Windows cannot identify the device. Check with its maker.",
        10 => "The device could not start. Reconnect it or update its driver.",
        11 => "The device reported incorrect settings. Update its firmware.",
        12 => "Another device needs the same resources. Disconnect unused hardware.",
        13 => "Windows could not verify the device. Install the maker’s driver.",
        14 => "Restart the PC to finish setup.",
        15 => "Windows needs to find this device again. Look for changes.",
        16 => "Some resources are missing. Reinstall the device.",
        17 => "An unknown resource was requested. Update the driver.",
        18 => "The driver needs to be installed again. Reinstall the device.",
        19 => "The driver settings are damaged. Reinstall the device.",
        20 => "An older driver could not load. Check for a current driver.",
        21 => "Windows is removing the device. Wait and refresh.",
        22 => "This device is off. Turn it on to use it.",
        23 => "The driver loader is still starting. Wait and refresh.",
        24 => "The device is missing or failed. Reconnect it and look for changes.",
        25 => "The device moved. Look for changes.",
        26 => "Setup started too early. Restart the PC.",
        27 => "No suitable hardware settings were found. Update the driver.",
        28 => "No driver is installed. Choose a folder with the maker’s driver.",
        29 => "The hardware is off. Check the PC’s firmware settings.",
        30 => "The device cannot share an interrupt. Try another slot.",
        31 => "Windows cannot load the required drivers. Update or reinstall them.",
        32 => "The driver service is off. Check Services in Task Manager.",
        33 => "Windows cannot determine the resources needed. Check firmware updates.",
        34 => "Manual setup is needed. Follow the maker’s instructions.",
        35 => "The firmware lacks device information. Ask the PC maker about updates.",
        36 => "Interrupt settings conflict. Check the PC’s firmware settings.",
        37 => "The driver could not start. Reinstall it.",
        38 => "An earlier driver is still in memory. Restart the PC.",
        39 => "The driver is missing or damaged. Reinstall it.",
        40 => "Driver registration is damaged. Reinstall the device.",
        41 => "The driver loaded but the hardware is missing. Reconnect it.",
        42 => "Windows found a duplicate device. Restart the PC.",
        43 => "The device reported a fault. Reconnect it, then check the driver.",
        44 => "An app stopped the device. Restart the PC.",
        45 => "Disconnected. Plug it back in to use it.",
        46 => "Windows is shutting down. Check again after startup.",
        47 => "Ready to eject. Unplug and reconnect it to use it again.",
        48 => "Windows blocked this driver. Get a newer driver from its maker.",
        49 => "Windows has too many saved device settings. Remove unused hidden devices.",
        50 => "Windows could not save the settings. Reinstall the device.",
        51 => "Another device must start first. Check other devices with problems.",
        52 => "Windows could not verify the driver signature. Get a signed driver.",
        53 => "The kernel debugger is using this device. Contact your administrator.",
        54 => "Windows is resetting this device. Wait and refresh.",
        55 => "The console is locked. Sign in locally and check again.",
        56 => "Windows is setting up this device group. Wait and refresh.",
        57 => "A virtual machine could not take the device. Check its hardware settings.",
        _ => "Windows reported a problem. Check the maker’s support site.",
    }
}
fn prop(node: u32, key: DEVPROPKEY) -> Vec<u8> {
    let mut data = vec![0u8; 512];
    let mut n = data.len() as u32;
    loop {
        // SAFETY: Windows writes at most n bytes. Resize on a long hardware ID list.
        let r = unsafe {
            CM_Get_DevNode_PropertyW(
                node,
                &key,
                &mut DEVPROPTYPE::default(),
                Some(data.as_mut_ptr()),
                &mut n,
                0,
            )
        };
        if r == CR_SUCCESS {
            data.truncate(n as _);
            return data;
        }
        if r != CR_BUFFER_SMALL || n as usize <= data.len() {
            return vec![];
        }
        data.resize(n as _, 0)
    }
}
pub fn list(hidden: bool) -> Result<Vec<Device>> {
    let flags = if hidden {
        0
    } else {
        CM_GETIDLIST_FILTER_PRESENT
    };
    let mut out = vec![];
    let mut len = 0;
    // SAFETY: the list size is in UTF-16 units. Only complete strings are passed to CM.
    unsafe {
        ensure!(
            CM_Get_Device_ID_List_SizeW(&mut len, None, flags) == CR_SUCCESS,
            "Windows could not count devices."
        );
        let mut ids = vec![0u16; len as usize + 1024];
        ensure!(
            CM_Get_Device_ID_ListW(None, &mut ids, flags) == CR_SUCCESS,
            "Devices changed. Refresh to try again."
        );
        for id in ids.split(|&n| n == 0).take_while(|s| !s.is_empty()) {
            let id = String::from_utf16_lossy(id);
            let mut node = 0;
            if CM_Locate_DevNodeW(
                &mut node,
                &HSTRING::from(&id),
                if hidden {
                    CM_LOCATE_DEVNODE_PHANTOM
                } else {
                    CM_LOCATE_DEVNODE_NORMAL
                },
            ) != CR_SUCCESS
            {
                continue;
            }
            let text = |key| {
                crate::registry::string(&prop(node, key))
                    .unwrap_or_default()
                    .trim_end_matches('\0')
                    .replace('\0', "\n")
            };
            let mut name = text(DEVPKEY_Device_FriendlyName);
            if name.is_empty() {
                name = text(DEVPKEY_Device_DeviceDesc)
            }
            if name.is_empty() {
                name = id.clone()
            }
            let mut kind = text(DEVPKEY_Device_Class);
            if kind.is_empty() {
                kind = "Other".into()
            }
            let mut code = CM_PROB::default();
            if CM_Get_DevNode_Status(&mut CM_DEVNODE_STATUS_FLAGS::default(), &mut code, node, 0)
                != CR_SUCCESS
            {
                code = CM_PROB_PHANTOM
            }
            let date = prop(node, DEVPKEY_Device_DriverDate)
                .try_into()
                .ok()
                .map(|v| {
                    let ticks = u64::from_le_bytes(v);
                    let at = glaze_app::when::local(
                        std::time::UNIX_EPOCH
                            + std::time::Duration::from_secs(
                                (ticks / 10000000)
                                    .saturating_sub(11644473600)
                                    .min(253402300799),
                            ),
                    );
                    format!("{:04}-{:02}-{:02}", at.wYear, at.wMonth, at.wDay)
                })
                .unwrap_or_default();
            out.push(Device {
                id,
                name,
                kind,
                maker: text(DEVPKEY_Device_Manufacturer),
                driver: text(DEVPKEY_Device_DriverVersion),
                date,
                location: text(DEVPKEY_Device_LocationInfo),
                hardware: text(DEVPKEY_Device_HardwareIds),
                code: code.0,
                advice: problem(code.0),
            });
        }
    }
    out.sort_by(|a, b| (a.code == 0, &a.kind, &a.name).cmp(&(b.code == 0, &b.kind, &b.name)));
    Ok(out)
}
pub struct Watch(HCMNOTIFICATION, *mut Handle<Message>);
unsafe extern "system" fn changed(
    _: HCMNOTIFICATION,
    ctx: *const std::ffi::c_void,
    _: CM_NOTIFY_ACTION,
    _: *const CM_NOTIFY_EVENT_DATA,
    _: u32,
) -> u32 {
    // SAFETY: the registration owns this handle until callbacks have drained.
    unsafe { (&*ctx.cast::<Handle<Message>>()).send(Message::Plug) }
    0
}
impl Watch {
    pub fn new(h: Handle<Message>) -> Option<Self> {
        let f = CM_NOTIFY_FILTER {
            cbSize: size_of::<CM_NOTIFY_FILTER>() as _,
            Flags: CM_NOTIFY_FILTER_FLAG_ALL_DEVICE_INSTANCES,
            FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINSTANCE,
            ..Default::default()
        };
        let mut reg = HCMNOTIFICATION::default();
        let ctx = Box::into_raw(Box::new(h));
        // SAFETY: stable boxed context is transferred to Watch on success.
        unsafe {
            if CM_Register_Notification(&f, Some(ctx.cast()), Some(changed), &mut reg) == CR_SUCCESS
            {
                Some(Self(reg, ctx))
            } else {
                drop(Box::from_raw(ctx));
                None
            }
        }
    }
}
impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: unregister waits for pending callbacks before the context is freed.
        unsafe {
            if CM_Unregister_Notification(self.0) == CR_SUCCESS {
                drop(Box::from_raw(self.1))
            }
        }
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq)]
pub enum Action {
    Scan,
    Enable,
    Disable,
    Uninstall,
    Update,
    Rollback,
}
impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::Scan => "Look for changes",
            Self::Enable => "Turn on",
            Self::Disable => "Turn off",
            Self::Uninstall => "Uninstall",
            Self::Update => "Update driver",
            Self::Rollback => "Roll back driver",
        }
    }
}
pub fn execute(action: Action, id: &str, folder: &str) -> Result<bool> {
    use Action::*;
    ensure!(
        !id.contains('\0') && !folder.contains('\0'),
        "Invalid device."
    );
    let mut reboot = windows::core::BOOL::default();
    // SAFETY: act only on the confirmed instance. SetupAPI structures declare their own sizes.
    unsafe {
        if action == Scan {
            let mut root = 0;
            ensure!(
                CM_Locate_DevNodeW(&mut root, None, CM_LOCATE_DEVNODE_NORMAL) == CR_SUCCESS
                    && CM_Reenumerate_DevNode(root, CM_REENUMERATE_SYNCHRONOUS) == CR_SUCCESS,
                "Could not scan devices."
            );
            return Ok(false);
        }
        ensure!(!id.is_empty(), "Select a device.");
        let set = Owned::new(SetupDiCreateDeviceInfoList(None, None)?);
        let mut dev = SP_DEVINFO_DATA {
            cbSize: size_of::<SP_DEVINFO_DATA>() as _,
            ..Default::default()
        };
        SetupDiOpenDeviceInfoW(*set, &HSTRING::from(id), None, 0, Some(&mut dev))?;
        match action {
            Enable | Disable => ensure!(
                if action == Enable {
                    CM_Enable_DevNode(dev.DevInst, 0)
                } else {
                    CM_Disable_DevNode(dev.DevInst, CM_DISABLE_PERSIST)
                } == CR_SUCCESS,
                "Windows declined the change."
            ),
            Uninstall => DiUninstallDevice(Default::default(), *set, &dev, 0, Some(&mut reboot))?,
            Rollback => DiRollbackDriver(*set, &dev, None, Default::default(), Some(&mut reboot))?,
            Update => {
                let mut params = SP_DEVINSTALL_PARAMS_W {
                    cbSize: size_of::<SP_DEVINSTALL_PARAMS_W>() as _,
                    ..Default::default()
                };
                SetupDiGetDeviceInstallParamsW(*set, Some(&dev), &mut params)?;
                let path = folder.encode_utf16().chain([0]).collect::<Vec<_>>();
                ensure!(
                    std::path::Path::new(folder).is_absolute()
                        && path.len() <= params.DriverPath.len(),
                    "Choose a shorter driver folder."
                );
                params.DriverPath[..path.len()].copy_from_slice(&path);
                params.Flags |= DI_QUIETINSTALL;
                params.FlagsEx |= DI_FLAGSEX_RECURSIVESEARCH;
                SetupDiSetDeviceInstallParamsW(*set, Some(&dev), &params)?;
                SetupDiBuildDriverInfoList(*set, Some(&mut dev), SPDIT_COMPATDRIVER)?;
                let mut driver = SP_DRVINFO_DATA_V2_W {
                    cbSize: size_of::<SP_DRVINFO_DATA_V2_W>() as _,
                    ..Default::default()
                };
                SetupDiEnumDriverInfoW(*set, Some(&dev), SPDIT_COMPATDRIVER, 0, &mut driver)?;
                DiInstallDevice(
                    None,
                    *set,
                    &dev,
                    Some(&driver),
                    Default::default(),
                    Some(&mut reboot),
                )?
            }
            Scan => unreachable!(),
        }
    }
    Ok(reboot.as_bool())
}
#[test]
fn explain_problems() {
    for code in 1..=57 {
        assert_ne!(problem(code), problem(999));
        assert!(problem(code).contains('.'))
    }
    assert!(problem(28).contains("driver"));
    assert!(problem(22).contains("off"))
}
