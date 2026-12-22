//! What apps may use, and what Windows collects and suggests.
use crate::{
    app::App,
    reg::{self, Flag, Hive},
    setting::{Group, Kind, Setting},
    ui,
};
use anyhow::Result;
use glaze_app::glaze_ui::icons::Icon;
use glaze_bars::privacy;

const STORE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";
const CONTENT: &str = r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager";
/// Where Windows keeps desktop programs, all under one switch.
const DESKTOP: &str = "NonPackaged";

/// The devices whose apps are listed: Windows' name and ours.
const DEVICES: [(&str, &str); 3] = [("webcam", "Camera"), ("microphone", "Microphone"), ("location", "Location")];

fn allowed(key: &str) -> Option<bool> {
    reg::text(Hive::User, key, "Value").map(|value| value == "Allow")
}
fn allow(key: &str, on: bool) -> Result<()> {
    reg::set_text(Hive::User, key, "Value", if on { "Allow" } else { "Deny" })
}

/// A switch for one thing Store apps may use.
macro_rules! consent {
    ($id:literal, $label:literal, $detail:literal, $words:literal, $name:literal) => {
        Setting {
            id: $id,
            label: $label,
            detail: $detail,
            words: $words,
            kind: Kind::Switch(
                || Some(allowed(&format!(r"{STORE}\{}", $name)) != Some(false)),
                |on| allow(&format!(r"{STORE}\{}", $name), on),
            ),
        }
    };
}

pub const GROUPS: &[Group] = &[
    Group {
        title: "Apps may use",
        settings: &[
            consent!("allow-camera", "Camera", "", "webcam permission", "webcam"),
            consent!("allow-microphone", "Microphone", "", "mic record permission", "microphone"),
            consent!("allow-location", "Location", "Wi-Fi networks nearby show only with this on.", "gps where", "location"),
            consent!("allow-contacts", "Contacts", "", "people address book", "contacts"),
            consent!("allow-calendar", "Calendar", "", "appointments", "appointments"),
            consent!("allow-messages", "Messages", "", "sms chat", "chat"),
            consent!("allow-account", "Your name and picture", "", "user account information", "userAccountInformation"),
        ],
    },
    Group {
        title: "Windows and Microsoft",
        settings: &[
            Setting {
                id: "advertising-id",
                label: "An advertising ID for apps",
                detail: "Lets ads in apps follow you from one app to another.",
                words: "tracking ads",
                kind: Kind::Flag(Flag::new(
                    r"Software\Microsoft\Windows\CurrentVersion\AdvertisingInfo",
                    "Enabled",
                    true,
                )),
            },
            Setting {
                id: "tailored",
                label: "Offers based on how you use this PC",
                detail: "",
                words: "tailored experiences diagnostic data ads tracking",
                kind: Kind::Flag(Flag::new(
                    r"Software\Microsoft\Windows\CurrentVersion\Privacy",
                    "TailoredExperiencesWithDiagnosticDataEnabled",
                    true,
                )),
            },
            Setting {
                id: "settings-suggestions",
                label: "Suggestions in Windows Settings",
                detail: "",
                words: "ads content",
                kind: Kind::Flag(Flag::new(CONTENT, "SubscribedContent-353694Enabled", true)),
            },
            Setting {
                id: "silent-apps",
                label: "Install suggested apps without asking",
                detail: "",
                words: "bloatware candy crush silent ads",
                kind: Kind::Flag(Flag::new(CONTENT, "SilentInstalledAppsEnabled", true)),
            },
            Setting {
                id: "app-launches",
                label: "Note which apps you open",
                detail: "For Windows’ own list of most used apps.",
                words: "tracking start history",
                kind: Kind::Flag(Flag::new(
                    r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced",
                    "Start_TrackProgs",
                    true,
                )),
            },
            Setting {
                id: "website-languages",
                label: "Tell websites which languages you read",
                detail: "",
                words: "tracking http accept",
                kind: Kind::Flag(Flag {
                    key: r"Control Panel\International\User Profile",
                    name: "HttpAcceptLanguageOptOut",
                    on: 0,
                    off: 1,
                    unset: true,
                }),
            },
            Setting {
                id: "web-search",
                label: "Web results in Windows search",
                detail: "Sends what you type in the Start menu to Bing.",
                words: "bing start menu",
                kind: Kind::Flag(Flag::new(
                    r"Software\Microsoft\Windows\CurrentVersion\Search",
                    "BingSearchEnabled",
                    true,
                )),
            },
            Setting {
                id: "online-speech",
                label: "Send your voice to Microsoft for dictation",
                detail: "",
                words: "speech recognition online",
                kind: Kind::Flag(Flag::new(
                    r"Software\Microsoft\Speech_OneCore\Settings\OnlineSpeechPrivacy",
                    "HasAccepted",
                    false,
                )),
            },
            Setting {
                id: "typing-data",
                label: "Send what you type and write to improve Windows",
                detail: "",
                words: "inking keyboard diagnostic tracking",
                kind: Kind::Flag(Flag::new(r"Software\Microsoft\Input\TIPC", "Enabled", false)),
            },
        ],
    },
];

/// An app that has asked for a device.
#[derive(Clone)]
pub struct User {
    key: String,
    name: String,
    on: bool,
    /// When it last used the device, as Windows notes it (FILETIME).
    last: Option<u64>,
}

/// The apps under each of [`DEVICES`], the last to use it first.
fn users() -> [Vec<User>; 3] {
    DEVICES.map(|(device, _)| {
        let root = format!(r"{STORE}\{device}");
        let last = |key: &str| reg::long(Hive::User, key, "LastUsedTimeStart").filter(|&at| at > 0);
        let mut found = Vec::new();
        for id in reg::children(Hive::User, &root) {
            let key = format!(r"{root}\{id}");
            if id == DESKTOP {
                // Windows has one switch for all of them; the last one to use it tells who.
                let used = reg::children(Hive::User, &key);
                let latest = used
                    .iter()
                    .filter_map(|program| Some((last(&format!(r"{key}\{program}"))?, privacy::name(program))))
                    .max();
                if !used.is_empty() {
                    found.push(User {
                        name: latest.as_ref().map_or("Desktop apps".into(), |(_, name)| format!("Desktop apps, such as {name}")),
                        on: allowed(&key) != Some(false),
                        last: latest.map(|(at, _)| at),
                        key,
                    });
                }
            } else if let Some(name) = super::apps::shown_name(&format!("{id}!App")) {
                found.push(User { name, on: allowed(&key) != Some(false), last: last(&key), key });
            }
        }
        found.sort_by_key(|user| std::cmp::Reverse(user.last));
        found
    })
}

pub fn load(app: &mut App) {
    app.read("users", users, |app, found| app.state.users = Some(found));
}

pub fn view(app: &App) -> Vec<ui::V> {
    let mut parts: Vec<_> = ui::groups(app, GROUPS).collect();
    // Quiet by default is the point of the page: one button for what only serves Microsoft.
    let collected = GROUPS[1].settings;
    if collected.iter().any(|setting| app.values.get(setting.id) == Some(&crate::setting::Value::On(true))) {
        parts.splice(
            1..1,
            ui::group(
                "",
                [ui::Row::new("Keep to yourself")
                    .detail("Turns off everything under “Windows and Microsoft” below.")
                    .icon(Icon::Lock)
                    .button(app, "Turn all off", move |app| {
                        for setting in collected {
                            app.set(setting, crate::setting::Value::On(false));
                        }
                    })],
            ),
        );
    }
    for ((_, title), users) in DEVICES.into_iter().zip(app.state.users.iter().flatten()) {
        if app.values.get(format!("allow-{}", title.to_lowercase()).as_str()) == Some(&crate::setting::Value::On(false)) {
            continue;
        }
        let rows = users.iter().map(|user| {
            let key = user.key.clone();
            let used = user.last.map_or("Not used yet".into(), |at| format!("Last used {}", super::moment(at)));
            ui::Row::new(user.name.clone()).key(user.key.clone()).detail(used).switch(app, user.on, move |app, on| {
                for user in app.state.users.iter_mut().flatten().flatten().filter(|user| user.key == key) {
                    user.on = on;
                }
                let key = key.clone();
                app.change(key.clone(), move || allow(&key, on))
            })
        });
        parts.extend(ui::group(&format!("{title}: who may use it"), rows));
    }
    parts.extend(ui::group(
        "",
        [
            ui::windows(app, "Diagnostic data", "What this PC sends to Microsoft about itself", "privacy-feedback"),
            ui::windows(app, "Files, pictures and other permissions", "", "privacy"),
        ],
    ));
    parts
}
