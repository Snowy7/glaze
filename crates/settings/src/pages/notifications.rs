//! Notifications: do not disturb, what may show, and each app's own switch.
use crate::{
    app::App,
    reg::{self, Flag, Hive},
    setting::{Group, Kind, Setting},
    ui,
};
use glaze_app::glaze_ui::icons::Icon;
use glaze_bars::flyouts::toggles::dnd;

const SETTINGS: &str = r"Software\Microsoft\Windows\CurrentVersion\Notifications\Settings";
const CONTENT: &str = r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager";

pub const GROUPS: &[Group] = &[
    Group {
        title: "",
        settings: &[
            Setting {
                id: "do-not-disturb",
                label: "Do not disturb",
                detail: "Notifications wait in the panel without a banner or a sound.",
                words: "dnd focus quiet silent",
                kind: Kind::Switch(dnd::read, |on| dnd::set(on).map_err(anyhow::Error::msg)),
            },
            Setting {
                id: "notifications",
                label: "Notifications from apps",
                detail: "",
                words: "toasts banners alerts",
                kind: Kind::Flag(Flag::new(
                    r"Software\Microsoft\Windows\CurrentVersion\PushNotifications",
                    "ToastEnabled",
                    true,
                )),
            },
            Setting {
                id: "notifications-sound",
                label: "Play a sound with them",
                detail: "",
                words: "notification mute",
                kind: Kind::Flag(Flag::new(SETTINGS, "NOC_GLOBAL_SETTING_ALLOW_NOTIFICATION_SOUND", true)),
            },
            Setting {
                id: "notifications-lock",
                label: "Show them on the lock screen",
                detail: "",
                words: "private",
                kind: Kind::Flag(Flag::new(SETTINGS, "NOC_GLOBAL_SETTING_ALLOW_TOASTS_ABOVE_LOCK", true)),
            },
        ],
    },
    Group {
        title: "From Windows itself",
        settings: &[
            Setting {
                id: "windows-tips",
                label: "Tips and suggestions",
                detail: "",
                words: "ads advice recommendations",
                kind: Kind::Flag(Flag::new(CONTENT, "SubscribedContent-338389Enabled", true)),
            },
            Setting {
                id: "windows-welcome",
                label: "What’s new after an update",
                detail: "",
                words: "welcome experience ads",
                kind: Kind::Flag(Flag::new(CONTENT, "SubscribedContent-310093Enabled", true)),
            },
            Setting {
                id: "windows-setup",
                label: "Ways to finish setting up this PC",
                detail: "The full-screen page that asks for an account, OneDrive and Edge.",
                words: "scoobe nag reminder ads",
                kind: Kind::Flag(Flag::new(
                    r"Software\Microsoft\Windows\CurrentVersion\UserProfileEngagement",
                    "ScoobeSystemSettingEnabled",
                    true,
                )),
            },
        ],
    },
];

/// An app that has sent notifications.
#[derive(Clone)]
pub struct Sender {
    /// What Windows calls it, and its key's name.
    id: String,
    name: String,
    on: bool,
}

fn senders() -> Vec<Sender> {
    let mut found: Vec<_> = reg::children(Hive::User, SETTINGS)
        .into_iter()
        .filter_map(|id| {
            let on = reg::number(Hive::User, &format!(r"{SETTINGS}\{id}"), "Enabled") != Some(0);
            Some(Sender { name: super::apps::shown_name(&id)?, id, on })
        })
        .collect();
    found.sort_by_key(|sender| sender.name.to_lowercase());
    found.dedup_by(|a, b| a.name == b.name && a.on == b.on);
    found
}

pub fn load(app: &mut App) {
    app.read("senders", senders, |app, found| app.state.senders = Some(found));
}

pub fn view(app: &App) -> Vec<ui::V> {
    let mut parts: Vec<_> = ui::groups(app, GROUPS).collect();
    let rows = app.state.senders.iter().flatten().map(|sender| {
        let id = sender.id.clone();
        ui::Row::new(sender.name.clone()).key(format!("sender/{}", sender.id)).switch(app, sender.on, move |app, on| {
            if let Some(sender) = app.state.senders.iter_mut().flatten().find(|sender| sender.id == id) {
                sender.on = on;
            }
            let id = id.clone();
            app.change(format!("sender/{id}"), move || {
                reg::set_number(Hive::User, &format!(r"{SETTINGS}\{id}"), "Enabled", on.into())
            });
        })
    });
    parts.extend(ui::group("Apps", rows));
    parts.extend(ui::group(
        "",
        [ui::Row::new("How the notification panel looks and opens")
            .icon(Icon::Palette)
            .link(app, Icon::ChevronRight, |_| super::studio())],
    ));
    parts
}
