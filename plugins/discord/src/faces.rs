use crate::model::{Call, Message, relative};
use glaze_plugin_sdk::{
    Align, Face, Role, Tone, View,
    view::{Command, Portrait},
};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Main,
    Call,
    Chats,
}
pub struct Context<'a> {
    pub call: Option<&'a Call>,
    pub messages: &'a [Message],
    pub pins: &'a [String],
    pub connected: bool,
    pub can_connect: bool,
    pub saved_login: bool,
    pub connecting: bool,
    pub busy: bool,
    pub notice: Option<&'a str>,
    pub now: u64,
}

const DENIED: &str =
    "Discord hasn't approved this app yet. Messages from Windows notifications still show here.";

fn command(label: impl Into<String>, action: impl Into<String>) -> Command {
    Command {
        label: label.into(),
        action: action.into(),
    }
}

fn stack(children: Vec<View>, gap: f32) -> View {
    View::Stack {
        children,
        gap: Some(gap),
    }
}

fn row(children: Vec<View>, gap: f32) -> View {
    View::Row {
        children,
        gap: Some(gap),
    }
}

fn centered(child: View) -> View {
    row(vec![View::Spacer, child, View::Spacer], 0.0)
}

fn message(text: &str, centered: bool) -> View {
    View::Paragraph {
        text: text.into(),
        centered,
    }
}

fn empty(c: &Context<'_>, kind: Kind, small: bool, notice: Option<&str>) -> View {
    let voice = kind == Kind::Call;
    let text = if !c.can_connect && !c.connected {
        "Add an application ID in this widget's settings"
    } else if let Some(notice) = notice {
        notice
    } else if c.connecting {
        "Connecting…"
    } else {
        match (c.connected, voice) {
            (true, true) => "No active call",
            (true, false) => "No recent chats",
            (false, true) => "See who’s talking",
            (false, false) => "Keep up with your chats",
        }
    };
    let mut children = vec![View::Spacer];
    if !(small && text == DENIED) {
        children.push(View::Icon {
            icon: if voice { "headphones" } else { "message" }.into(),
            size: Some(if small { 23.0 } else { 30.0 }),
            color: Some(Tone::Secondary),
        });
    }
    children.push(message(text, true));
    if c.can_connect && !c.connected && !c.connecting {
        children.push(centered(View::button("Connect Discord", "authorize")));
    }
    children.push(View::Spacer);
    stack(children, if small { 4.0 } else { 8.0 })
}

pub fn face(c: Context<'_>, kind: Kind, small: bool) -> Face {
    let call = c.call.filter(|_| kind != Kind::Chats);
    let pins = if c.connected { c.pins } else { &[] };
    let chats = kind != Kind::Call && (!c.messages.is_empty() || !pins.is_empty());
    let notice = c.notice.map(|s| if s == "Access denied" { DENIED } else { s });
    let mut title = None;
    let mut note = None;
    let mut link = None;
    let mut footer = None;
    let child = if let Some(call) = call {
        let room = if call.channel.trim().is_empty() {
            "Voice call"
        } else {
            &call.channel
        };
        footer = notice
            .or((!call.can_control).then_some("Call is read only"))
            .map(str::to_owned);
        let enabled = call.can_control && !c.busy;
        let mute = toggle("mute", "mic", "Mute", "Unmute", call.muted, enabled);
        let leave = View::RoundButton {
            label: "Leave call".into(),
            action: "leave".into(),
            icon: "phone-down".into(),
            enabled,
            selected: false,
            color: Some(Tone::Destructive),
        };
        if kind == Kind::Call && !small {
            title = Some(room.into());
            note = Some(match call.participants.len() {
                1 => "1 person".into(),
                n => format!("{n} people"),
            });
            let deafen = toggle(
                "deafen",
                "headphones",
                "Deafen",
                "Undeafen",
                call.deafened,
                enabled,
            );
            stack(
                vec![
                    people(call, None),
                    row(vec![View::Spacer, mute, deafen, leave, View::Spacer], 10.0),
                ],
                4.0,
            )
        } else if small && kind == Kind::Call {
            stack(
                vec![
                    View::Spacer,
                    people(call, Some(34.0)),
                    View::Text {
                        text: room.into(),
                        role: Role::Headline,
                        color: None,
                        align: Align::Center,
                    },
                    centered(mute),
                    View::Spacer,
                ],
                3.0,
            )
        } else {
            let mut body = if small {
                vec![
                    View::text(room, Role::Headline),
                    row(vec![people(call, Some(25.0)), View::Spacer, mute, leave], 3.0),
                ]
            } else {
                vec![row(
                    vec![
                        people(call, Some(30.0)),
                        View::text(room, Role::Headline),
                        mute,
                        leave,
                    ],
                    8.0,
                )]
            };
            if chats {
                body.push(conversations(&c, pins, small, None, true));
            } else {
                body.push(View::Empty {
                    title: "No recent chats".into(),
                    icon: None,
                    detail: None,
                });
            }
            stack(body, if small { 5.0 } else { 10.0 })
        }
    } else if chats {
        title = Some("Discord".into());
        if !c.connected && c.can_connect {
            if c.connecting {
                note = Some("Connecting…".into());
            } else {
                link = Some(command("Connect", "authorize"));
            }
        }
        conversations(&c, pins, small, notice, false)
    } else {
        empty(&c, kind, small, notice)
    };
    Face {
        body: View::Panel {
            title,
            note,
            link,
            menu: (c.connected || c.saved_login).then(|| command("Disconnect Discord account", "forget")),
            child: Box::new(child),
        },
        footer,
        refresh: false,
    }
}

fn toggle(action: &str, icon: &str, off: &str, on: &str, selected: bool, enabled: bool) -> View {
    View::RoundButton {
        label: if selected { on } else { off }.into(),
        action: action.into(),
        icon: if selected {
            format!("{icon}-off")
        } else {
            icon.into()
        },
        enabled,
        selected,
        color: None,
    }
}

fn people(call: &Call, overlap: Option<f32>) -> View {
    let size = overlap.unwrap_or(match call.participants.len() {
        0..=2 => 56.0,
        3..=6 => 44.0,
        _ => 36.0,
    });
    let mut participants: Vec<_> = call.participants.iter().collect();
    // Keep the current speaker visible even in a collapsed group.
    participants.sort_by_key(|p| !p.speaking);
    let items = participants
        .into_iter()
        .map(|p| Portrait {
            image: p.image,
            name: p.name.clone(),
            speaking: p.speaking,
            badge: if p.deafened {
                Some("headphones-off".into())
            } else if p.muted {
                Some("mic-off".into())
            } else {
                None
            },
            ..Default::default()
        })
        .collect();
    View::Portraits {
        items,
        size,
        overlap: overlap.is_some(),
    }
}

fn conversations(c: &Context<'_>, pins: &[String], small: bool, notice: Option<&str>, strip: bool) -> View {
    let mut rows = Vec::new();
    if small
        && strip
        && c.messages.is_empty()
        && let Some(id) = pins.first()
    {
        return chat(
            &Message {
                channel_id: id.clone(),
                author: "Pinned chat".into(),
                content: "Open in Discord".into(),
                ..Default::default()
            },
            c.now,
            false,
        );
    }
    if !pins.is_empty() && !(strip && small) {
        let items = pins
            .iter()
            .take(if small { 3 } else { pins.len() })
            .map(|id| {
                let m = c.messages.iter().find(|m| m.channel_id == *id);
                let name = m.map_or("Pinned chat", |m| &m.author);
                Portrait {
                    image: m.and_then(|m| m.image),
                    name: name.into(),
                    unread: m.is_some_and(|m| m.unread),
                    action: Some(command(
                        m.map_or_else(|| name.to_owned(), |m| format!("{name} · {}", m.content)),
                        format!("open:{id}"),
                    )),
                    badge: Some("pin-filled".into()),
                    badge_action: Some(command("Unpin chat", format!("unpin:{id}"))),
                    ..Default::default()
                }
            })
            .collect();
        rows.push(View::Portraits {
            items,
            size: if small { 38.0 } else { 46.0 },
            overlap: false,
        });
    }
    if small && notice.is_none() {
        if let Some(pins) = rows.pop() {
            return pins;
        }
        if let Some(m) = c.messages.first() {
            return stack(vec![View::Spacer, chat(m, c.now, false), View::Spacer], 0.0);
        }
    }
    rows.extend(
        c.messages
            .iter()
            .filter(|m| !pins.contains(&m.channel_id))
            .map(|m| chat(m, c.now, true)),
    );
    if let Some(notice) = notice {
        if small {
            rows.truncate(1);
        }
        rows.insert(0, message(notice, false));
    }
    View::Scroll {
        id: "activity".into(),
        on_reach_end: None,
        child: Box::new(stack(rows, 6.0)),
    }
}

fn chat(m: &Message, now: u64, show_pin: bool) -> View {
    let id = &m.channel_id;
    let mut children = vec![View::Avatar {
        image: m.image,
        name: m.author.clone(),
        size: 32.0,
        speaking: false,
        detail: Some(m.content.clone()),
        note: (m.received != 0).then(|| relative(m.received, now)),
        unread: m.unread,
        action: Some(if id.is_empty() {
            "open".into()
        } else {
            format!("open:{id}")
        }),
    }];
    if show_pin && !id.is_empty() {
        children.push(View::IconButton {
            label: "Pin chat".into(),
            action: format!("pin:{id}"),
            icon: "pin".into(),
            enabled: true,
        });
    }
    row(children, 3.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Participant;
    use serde_json::Value;
    #[test]
    fn discord_faces() {
        let mut output = serde_json::json!({});
        let now = 1_800_000_000;
        for (id, kind) in [("main", Kind::Main), ("call", Kind::Call), ("chats", Kind::Chats)] {
            for state in [
                "empty",
                "no-id",
                "windows",
                "notifications",
                "six",
                "denied",
                "connecting",
                "idle",
                "one",
                "many",
                "readonly",
            ] {
                let connected = matches!(state, "idle" | "six" | "one" | "many" | "readonly");
                let names = [
                    "Ada Park",
                    "Sam",
                    "Devin Marshall with an exceptionally long display name",
                    "Hana",
                    "Nora",
                    "Joel",
                    "Mohammed",
                    "Ali",
                ];
                let count = match state {
                    "one" => 1,
                    "six" => 6,
                    "notifications" | "windows" | "many" | "readonly" => names.len(),
                    "denied" => 1,
                    _ => 0,
                };
                let call = Call {
                    channel: if state == "six" {
                        "A very long room name that should wrap up neatly"
                    } else {
                        "Design room"
                    }
                    .into(),
                    can_control: state != "readonly",
                    muted: state != "one",
                    deafened: state == "six",
                    participants: names
                        .iter()
                        .take(count)
                        .enumerate()
                        .map(|(i, n)| Participant {
                            name: n.to_string(),
                            image: (i == 0 && state != "readonly").then_some(909_090),
                            speaking: i == 0,
                            muted: i == 1,
                            deafened: i == 2,
                            ..Default::default()
                        })
                        .collect(),
                    ..Default::default()
                };
                let previews = [
                    "Meet for lunch?",
                    "👋",
                    "A very long message that cannot fit on a single line at any size without truncating",
                    "Attachment",
                    "Shared a link",
                    "Preview hidden",
                    "Hello",
                    "See you soon",
                ];
                let messages = names
                    .iter()
                    .take(count)
                    .enumerate()
                    .map(|(i, n)| Message {
                        channel_id: if connected { i.to_string() } else { String::new() },
                        author: n.to_string(),
                        received: now - (i as u64) * 125,
                        content: previews[i].into(),
                        image: (connected && i == 0 && state != "readonly").then_some(909_090),
                        unread: connected && (i == 0 || i == 1),
                        ..Default::default()
                    })
                    .collect::<Vec<_>>();
                let pins = if count > 1 && connected {
                    vec!["0".into(), "2".into(), "3".into()]
                } else {
                    vec![]
                };
                for size in ["small", "medium", "large"] {
                    let f = face(
                        Context {
                            call: (connected && count > 0).then_some(&call),
                            messages: &messages,
                            pins: &pins,
                            connected,
                            saved_login: connected,
                            can_connect: !matches!(state, "no-id" | "notifications"),
                            connecting: state == "connecting",
                            busy: false,
                            now,
                            notice: (state == "denied").then_some("Access denied"),
                        },
                        kind,
                        size == "small",
                    );
                    output[id][state][size] = serde_json::to_value(f).unwrap();
                }
            }
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("golden/faces.json");
        if std::env::var_os("GLAZE_BLESS").is_some() {
            std::fs::write(&path, serde_json::to_vec_pretty(&output).unwrap()).unwrap();
        }
        let expected: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert!(expected == output, "Discord face fixtures changed");
    }
}
