//! Bluetooth: what is paired, and pairing something new.
use crate::{
    app::{App, Message},
    pages::Page,
    ui,
};
use anyhow::{Context, Error, Result, bail};
use glaze_app::{Handle, glaze_ui::icons::Icon, kit::AlertDialog};
use glaze_bars::flyouts::{controls, quick::{QuickLane, RadioKind}};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Sender},
    },
    time::Duration,
};
use windows::{
    Devices::Enumeration::*,
    Foundation::{IPropertyValue, TypedEventHandler},
    core::{HSTRING, Interface},
};

/// Classic Bluetooth and Low Energy, by the names Windows gives the two protocols.
const PROTOCOLS: [&str; 2] = ["{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}", "{bb7bb05e-5972-42b5-94fc-76eaa7084d49}"];
const CONNECTED: &str = "System.Devices.Aep.IsConnected";
const CATEGORY: &str = "System.Devices.Aep.Category";
/// How long a look around lasts, as Windows' own does.
const LOOK: Duration = Duration::from_secs(30);

#[derive(Clone)]
pub struct Device {
    id: String,
    name: String,
    connected: bool,
    glyph: Icon,
}

/// A code to compare or type, and where the answer goes.
pub struct Code {
    device: String,
    code: String,
    /// Shown for the person to type on the device, with nothing to answer here.
    shown_only: bool,
    answer: Sender<bool>,
}

#[derive(Default)]
pub struct State {
    paired: Option<Vec<Device>>,
    near: Vec<Device>,
    /// Set to end the look around.
    looking: Option<Arc<AtomicBool>>,
    pairing: Option<String>,
    pub code: Option<Code>,
}

fn glyph(category: &str) -> Icon {
    let has = |words: &[&str]| words.iter().any(|word| category.contains(word));
    if has(&["Headset", "Headphone", "Audio.Head"]) {
        Icon::Headphones
    } else if has(&["Audio", "Speaker"]) {
        Icon::Speaker
    } else if has(&["Keyboard"]) {
        Icon::Keyboard
    } else if has(&["Mouse", "Pointer"]) {
        Icon::Pointer
    } else if has(&["Computer"]) {
        Icon::Desktop
    } else if has(&["Imaging", "Camera"]) {
        Icon::Camera
    } else {
        Icon::Bluetooth
    }
}

fn device(info: &DeviceInformation) -> Option<Device> {
    let name = info.Name().ok()?.to_string();
    let property = |name: &str| info.Properties().ok()?.Lookup(&HSTRING::from(name)).ok()?.cast::<IPropertyValue>().ok();
    let category = property(CATEGORY)
        .and_then(|value| {
            let mut names = windows::core::Array::new();
            value.GetStringArray(&mut names).ok()?;
            Some(names.iter().map(ToString::to_string).collect::<Vec<_>>().join(" "))
        })
        .unwrap_or_default();
    (!name.is_empty()).then(|| Device {
        id: info.Id().map(|id| id.to_string()).unwrap_or_default(),
        connected: property(CONNECTED).and_then(|value| value.GetBoolean().ok()).unwrap_or(false),
        glyph: glyph(&category),
        name,
    })
}

/// What Windows is asked for: devices of either kind, paired or not.
fn query(paired: bool) -> HSTRING {
    let kinds = PROTOCOLS.map(|id| format!("System.Devices.Aep.ProtocolId:=\"{id}\"")).join(" OR ");
    let flag = |name: &str, on: bool| format!("System.Devices.Aep.{name}:=System.StructuredQueryType.Boolean#{on}");
    // Known devices need no search with the radio, which takes half a minute.
    let which = if paired {
        format!("({} OR {})", flag("IsPaired", true), flag("Bluetooth.IssueInquiry", false))
    } else {
        flag("IsPaired", false)
    };
    HSTRING::from(format!("({kinds}) AND {which}"))
}

fn properties() -> windows_collections::IIterable<HSTRING> {
    windows_collections::IIterable::from([CONNECTED, CATEGORY].map(HSTRING::from).to_vec())
}

fn paired() -> Vec<Device> {
    let all = || {
        DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
            &query(true),
            &properties(),
            DeviceInformationKind::AssociationEndpoint,
        )?
        .join()
    };
    let mut found: Vec<_> = match all() {
        Ok(found) => found
            .into_iter()
            .filter(|info| info.Pairing().and_then(|pairing| pairing.IsPaired()).unwrap_or(false))
            .filter_map(|info| device(&info))
            .collect(),
        Err(error) => {
            log::warn!("listing Bluetooth devices: {error}");
            Vec::new()
        }
    };
    found.sort_by_key(|device| (!device.connected, device.name.to_lowercase()));
    // A device of both kinds answers twice.
    found.dedup_by(|a, b| a.name == b.name);
    found
}

pub fn load(app: &mut App) {
    app.read("bluetooth", paired, |app, found| app.state.bluetooth.paired = Some(found));
    app.read("controls", controls::read, |app, now| app.state.controls = Some(now));
}

/// Watches for devices that want to pair, and shows each as it answers.
fn look(handle: &Handle<Message>, stop: &AtomicBool) -> Result<()> {
    let watcher = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
        &query(false),
        &properties(),
        DeviceInformationKind::AssociationEndpoint,
    )?;
    let tell = handle.clone();
    watcher.Added(&TypedEventHandler::new(move |_, info: windows::core::Ref<DeviceInformation>| {
        if let Some(new) = info.as_ref().and_then(device) {
            tell.send(Box::new(move |app| {
                let near = &mut app.state.bluetooth.near;
                if !near.iter().any(|own| own.id == new.id || own.name == new.name) {
                    near.push(new);
                }
            }));
        }
        Ok(())
    }))?;
    let gone = handle.clone();
    watcher.Removed(&TypedEventHandler::new(move |_, info: windows::core::Ref<DeviceInformationUpdate>| {
        if let Some(id) = info.as_ref().and_then(|info| info.Id().ok()) {
            gone.send(Box::new(move |app| app.state.bluetooth.near.retain(|own| id != own.id.as_str())));
        }
        Ok(())
    }))?;
    // Without a listener for updates the watcher never says a device is gone.
    watcher.Updated(&TypedEventHandler::new(|_, _| Ok(())))?;
    watcher.Start()?;
    let mut left = LOOK;
    while !stop.load(Ordering::Relaxed) && !left.is_zero() {
        std::thread::sleep(Duration::from_millis(200));
        left = left.saturating_sub(Duration::from_millis(200));
    }
    watcher.Stop()?;
    Ok(())
}

fn start_looking(app: &mut App) {
    let stop = Arc::new(AtomicBool::new(false));
    app.state.bluetooth.near.clear();
    app.state.bluetooth.looking = Some(stop.clone());
    let handle = app.handle.clone();
    app.slow("bluetooth-look", move || look(&handle, &stop), |app, done| {
        app.state.bluetooth.looking = None;
        if let Err(error) = done {
            app.fail(&error);
        }
    });
}

/// Ends the look around, when the person leaves or has found their device.
pub fn stop(app: &mut App) {
    if let Some(stop) = &app.state.bluetooth.looking {
        stop.store(true, Ordering::Relaxed);
    }
}

fn pair(handle: &Handle<Message>, id: &str, name: &str) -> Result<()> {
    let info = DeviceInformation::CreateFromIdAsync(&HSTRING::from(id))?.join().context("The device is not near any more")?;
    let custom = info.Pairing()?.Custom()?;
    let (ask, name) = (handle.clone(), name.to_owned());
    custom.PairingRequested(&TypedEventHandler::new(
        move |_, args: windows::core::Ref<DevicePairingRequestedEventArgs>| {
            let args = args.ok()?;
            let kind = args.PairingKind()?;
            if kind == DevicePairingKinds::ConfirmOnly {
                return args.Accept();
            }
            let (answer, told) = mpsc::channel();
            let shown_only = kind == DevicePairingKinds::DisplayPin;
            let code = Code { device: name.clone(), code: args.Pin()?.to_string(), shown_only, answer };
            ask.send(Box::new(move |app| app.state.bluetooth.code = Some(code)));
            // Windows waits for this handler, and gives up by itself after a while.
            if shown_only || told.recv_timeout(Duration::from_secs(45)).unwrap_or(false) {
                args.Accept()?;
            }
            Ok(())
        },
    ))?;
    let kinds = DevicePairingKinds::ConfirmOnly | DevicePairingKinds::ConfirmPinMatch | DevicePairingKinds::DisplayPin;
    let result = custom.PairAsync(kinds)?.join()?.Status()?;
    match result {
        DevicePairingResultStatus::Paired | DevicePairingResultStatus::AlreadyPaired => Ok(()),
        DevicePairingResultStatus::RejectedByHandler | DevicePairingResultStatus::PairingCanceled => Ok(()),
        DevicePairingResultStatus::AuthenticationTimeout | DevicePairingResultStatus::ConnectionRejected => {
            bail!("The device did not agree. Put it in pairing mode and try again.")
        }
        DevicePairingResultStatus::NotReadyToPair => bail!("The device is not ready. Put it in pairing mode and try again."),
        other => bail!("The device could not be paired (Windows says {}).", other.0),
    }
}

fn start_pairing(app: &mut App, device: &Device) {
    stop(app);
    let (id, name, handle) = (device.id.clone(), device.name.clone(), app.handle.clone());
    app.state.bluetooth.pairing = Some(id.clone());
    app.notice = None;
    app.slow("bluetooth-pair", move || pair(&handle, &id, &name), |app, done| {
        let state = &mut app.state.bluetooth;
        (state.pairing, state.code) = (None, None);
        match done {
            Ok(()) => state.near.clear(),
            Err(error) => app.fail(&error),
        }
        if app.page == Page::Bluetooth {
            app.load();
        }
    });
}

fn unpair(id: &str) -> Result<()> {
    let info = DeviceInformation::CreateFromIdAsync(&HSTRING::from(id))?.join()?;
    let status = info.Pairing()?.UnpairAsync()?.join()?.Status()?;
    match status {
        DeviceUnpairingResultStatus::Unpaired | DeviceUnpairingResultStatus::AlreadyUnpaired => Ok(()),
        DeviceUnpairingResultStatus::AccessDenied => bail!("Windows did not let the device go. Try it as an administrator."),
        _ => bail!("Windows could not remove the device."),
    }
}

/// The code to compare, over the page.
pub fn dialog(app: &App) -> Option<ui::Dialog> {
    let Code { device, code, shown_only, answer } = app.state.bluetooth.code.as_ref()?;
    let reply = |yes: bool| {
        let answer = answer.clone();
        move |app: &mut App| {
            let _ = answer.send(yes);
            app.state.bluetooth.code = None;
        }
    };
    let (title, body) = if *shown_only {
        (format!("Type {code} on {device}"), "Then press Enter there.")
    } else {
        (format!("Does {device} show {code}?"), "Pair only when both show the same.")
    };
    let dialog = AlertDialog::new(title, body, reply(*shown_only));
    Some(dialog.confirm(if *shown_only { "Done" } else { "Yes, pair" }, reply(true)).build())
}

pub fn view(app: &App) -> Vec<ui::V> {
    let state = &app.state.bluetooth;
    let radio = app.state.controls.as_ref().map(|now| now.radios.iter().find(|radio| radio.kind == RadioKind::Bluetooth));
    let on = match radio {
        None => return vec![ui::waiting("Looking for Bluetooth…")],
        Some(None) => return vec![ui::waiting("This PC has no Bluetooth")],
        Some(Some(radio)) => radio.on,
    };
    let switch = ui::Row::new("Bluetooth").icon(Icon::Bluetooth).switch(app, on, |app, on| {
        for radio in app.state.controls.iter_mut().flat_map(|now| &mut now.radios) {
            if radio.kind == RadioKind::Bluetooth {
                radio.on = on;
            }
        }
        app.change("bluetooth", move || QuickLane::new().set_radio(RadioKind::Bluetooth, on).map_err(Error::msg));
    });
    let mut parts = Vec::from_iter(ui::group("", [switch]));
    if !on {
        return parts;
    }
    parts.extend(ui::group(
        "Your devices",
        state.paired.iter().flatten().map(|own| {
            let (id, name) = (own.id.clone(), own.name.clone());
            ui::Row::new(own.name.clone())
                .key(format!("paired/{}", own.id))
                .detail(if own.connected { "Connected" } else { "Not connected" })
                .icon(own.glyph.clone())
                .button(app, "Remove", move |app| {
                    let id = id.clone();
                    app.confirm(&format!("Remove {name}?"), "Using it again needs pairing it again.", "Remove", move |app| {
                        let id = id.clone();
                        app.change("unpair", move || unpair(&id));
                    });
                })
        }),
    ));
    let looking = state.looking.is_some();
    let add = ui::Row::new("Add a device")
        .detail(if looking { "Looking around. Put the device in pairing mode." } else { "Headphones, a controller, a phone…" })
        .icon(Icon::Add);
    let add = if looking { add.button(app, "Stop", stop) } else { add.button(app, "Look for devices", start_looking) };
    let mut new = vec![add];
    new.extend(state.near.iter().map(|own| {
        let row = ui::Row::new(own.name.clone()).key(format!("near/{}", own.id)).icon(own.glyph.clone());
        if state.pairing.as_ref() == Some(&own.id) {
            return row.fact(app, "Pairing…");
        }
        let device = own.clone();
        row.button(app, "Pair", move |app| start_pairing(app, &device))
    }));
    parts.extend(ui::group("", new));
    parts.extend(ui::group("More", [
        ui::Row::new("Send or receive files").detail("Use Bluetooth File Transfer")
            .link(app, Icon::External, |app| {
                if let Some(root) = std::env::var_os("SystemRoot") {
                    let tool = std::path::PathBuf::from(root).join("System32").join("fsquirt.exe");
                    app.window.modal(move |owner| ui::shell_open(owner, &tool.to_string_lossy(), ""));
                }
            }),
        ui::windows(app, "Printers, cameras and other devices", "", "connecteddevices"),
    ]));
    parts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_shows_as_what_it_is() {
        assert_eq!(glyph("Audio.Headset Audio"), Icon::Headphones);
        assert_eq!(glyph("Input.Keyboard"), Icon::Keyboard);
        assert_eq!(glyph(""), Icon::Bluetooth);
    }

    #[test]
    fn paired_devices_are_listed_at_once() {
        // SAFETY: a plain call. The app's worker lives as long as the program does; this thread
        // doesn't, and Windows still works on the query after it has answered.
        unsafe { windows::Win32::System::Com::CoIncrementMTAUsage() }.unwrap();
        let start = std::time::Instant::now();
        DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
            &query(true),
            &properties(),
            DeviceInformationKind::AssociationEndpoint,
        )
        .unwrap()
        .join()
        .unwrap();
        assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
    }
}
