use serde::{Deserialize, Serialize};
use serde_json::Value;
#[cfg(test)]
use serde_json::json;

pub const MAX_FRAME: usize = 512 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Participant {
    pub id: String,
    pub name: String,
    pub avatar: String,
    pub image: Option<u32>,
    pub speaking: bool,
    pub muted: bool,
    pub deafened: bool,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Call {
    pub channel_id: String,
    pub channel: String,
    pub participants: Vec<Participant>,
    pub muted: bool,
    pub deafened: bool,
    pub can_control: bool,
}
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Message {
    pub id: String,
    pub channel_id: String,
    pub author: String,
    pub author_id: String,
    pub avatar: String,
    pub image: Option<u32>,
    pub received: u64,
    pub unread: bool,
    pub content: String,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    pub client_id: String,
    pub account: String,
    pub expiry: u64,
    pub pins: Vec<String>,
    pub recent: Vec<String>,
}
pub const MAX_PINS: usize = 8;
pub const MAX_RECENT: usize = 12;
#[derive(Default, Clone, PartialEq, Eq)]
pub struct Config {
    pub client_id: String,
}
impl Config {
    pub fn parse(value: &Value) -> Result<Self, String> {
        let client_id = option_env!("GLAZE_DISCORD_APP_ID")
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| value["clientId"].as_str().unwrap_or(""))
            .to_owned();
        if !client_id.is_empty() {
            snowflake(&client_id).map_err(|_| "Invalid application ID")?;
        }
        Ok(Self { client_id })
    }
}
pub fn avatar(user: &Value) -> String {
    let id = text(user, "id");
    let hash = text(user, "avatar");
    if snowflake(&id).is_err()
        || hash.is_empty()
        || hash.len() > 64
        || !hash.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return String::new();
    }
    format!("https://cdn.discordapp.com/avatars/{id}/{hash}.png?size=64")
}
pub fn preview(m: &Value) -> String {
    if m["blocked"] == true {
        return "Preview hidden".into();
    }
    let content = text(m, "content");
    if !content.trim().is_empty() {
        content
    } else if m["attachments"].as_array().is_some_and(|v| !v.is_empty()) {
        "Attachment".into()
    } else if m["embeds"].as_array().is_some_and(|v| !v.is_empty()) {
        "Shared a link".into()
    } else {
        "New message".into()
    }
}
pub fn upsert(messages: &mut Vec<Message>, message: Message) {
    if messages.iter().any(|m| {
        m.channel_id == message.channel_id
            && m.id.parse::<u64>().unwrap_or(0) >= message.id.parse::<u64>().unwrap_or(0)
    }) {
        return;
    }
    messages.retain(|m| m.channel_id != message.channel_id);
    messages.push(message);
    messages.sort_by_cached_key(|m| std::cmp::Reverse(m.id.parse::<u64>().unwrap_or(0)));
    messages.truncate(30);
}

// Keep toast IDs until dismissal. Removing a sender's newest card reveals their previous one.
#[derive(Default)]
pub struct Toasts(Vec<Message>);
impl Toasts {
    pub fn update(&mut self, payload: &str) {
        let Ok(event) = serde_json::from_str::<Value>(payload) else {
            return;
        };
        let c = &event["card"];
        let Some(id) = event["id"].as_u64().or_else(|| c["id"].as_u64()) else {
            return;
        };
        let id = id.to_string();
        self.0.retain(|m| m.id != id);
        if event["kind"] != "added" {
            return;
        }
        let app = text(c, "appId").to_ascii_lowercase();
        if !matches!(
            app.as_str(),
            "com.squirrel.discord.discord"
                | "com.squirrel.discordptb.discordptb"
                | "com.squirrel.discordcanary.discordcanary"
        ) && !(app.starts_with("discordinc.") && app.contains("!discord"))
        {
            return;
        }
        let title = text(c, "title");
        let body = text(c, "body");
        let hidden = c["blocked"] == true
            || body.trim().is_empty()
            || title.trim().is_empty()
            || title == "Notification";
        let at = c["at"]
            .as_u64()
            .unwrap_or_default()
            .saturating_sub(116_444_736_000_000_000);
        self.0.push(Message {
            id,
            author: if hidden { "Discord".into() } else { title },
            content: if hidden {
                "Preview hidden".into()
            } else {
                body
            },
            received: at / 10_000_000,
            ..Default::default()
        });
        self.0
            .sort_by_key(|m| std::cmp::Reverse((m.received, m.id.parse::<u64>().unwrap_or(0))));
        self.0.truncate(64);
    }
    pub fn grouped(&self) -> Vec<Message> {
        let mut seen = std::collections::BTreeSet::new();
        self.0
            .iter()
            .filter(|m| seen.insert(&m.author))
            .take(30)
            .cloned()
            .collect()
    }
}
pub fn relative(at: u64, now: u64) -> String {
    let seconds = now.saturating_sub(at);
    match seconds {
        0..60 => "now".into(),
        60..3600 => format!("{}m", seconds / 60),
        3600..86400 => format!("{}h", seconds / 3600),
        _ => format!("{}d", seconds / 86400),
    }
}
pub fn text(value: &Value, key: &str) -> String {
    value[key]
        .as_str()
        .unwrap_or_default()
        .chars()
        .take(2000)
        .collect()
}
pub fn snowflake(id: &str) -> Result<(), String> {
    if !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit()) {
        Ok(())
    } else {
        Err("Expected a numeric Discord ID".into())
    }
}
pub fn frame(op: u32, payload: &[u8]) -> Result<Vec<u8>, String> {
    if payload.len() > MAX_FRAME {
        return Err("Discord frame exceeds 512 KiB".into());
    }
    let mut bytes = Vec::with_capacity(payload.len() + 8);
    bytes.extend(op.to_le_bytes());
    bytes.extend((payload.len() as u32).to_le_bytes());
    bytes.extend(payload);
    Ok(bytes)
}
#[derive(Default)]
pub struct Decoder {
    buffer: Vec<u8>,
}
impl Decoder {
    /// Keeps incomplete headers/bodies between pipe events, and emits coalesced frames in order.
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<(u32, Vec<u8>)>, String> {
        // Host chunks are bounded; a partial maximum frame plus one chunk is sufficient.
        if self.buffer.len() + bytes.len() > MAX_FRAME * 2 + 16 {
            return Err("Discord receive buffer exceeded".into());
        }
        self.buffer.extend_from_slice(bytes);
        let mut output = Vec::new();
        while self.buffer.len() >= 8 {
            let op = u32::from_le_bytes(self.buffer[..4].try_into().unwrap());
            let len = u32::from_le_bytes(self.buffer[4..8].try_into().unwrap()) as usize;
            if len > MAX_FRAME {
                return Err("Discord frame exceeds 512 KiB".into());
            }
            if self.buffer.len() < len + 8 {
                break;
            }
            output.push((op, self.buffer[8..8 + len].to_vec()));
            self.buffer.drain(..8 + len);
        }
        Ok(output)
    }
}
pub fn parse_call(
    channel: &Value,
    settings: &Value,
    can_control: bool,
    previous: Option<&Call>,
) -> Option<Call> {
    if snowflake(&text(channel, "id")).is_err() {
        return None;
    }
    let participants = channel["voice_states"]
        .as_array()
        .into_iter()
        .flatten()
        .take(100)
        .map(|p| {
            let id = text(&p["user"], "id");
            Participant {
                speaking: previous.is_some_and(|c| {
                    c.channel_id == channel["id"]
                        && c.participants.iter().any(|v| v.id == id && v.speaking)
                }),
                avatar: avatar(&p["user"]),
                image: None,
                id,
                name: p["nick"]
                    .as_str()
                    .or(p["user"]["global_name"].as_str())
                    .or(p["user"]["username"].as_str())
                    .unwrap_or("Discord user")
                    .chars()
                    .take(200)
                    .collect(),
                muted: p["voice_state"]["mute"].as_bool().unwrap_or(false)
                    || p["voice_state"]["self_mute"].as_bool().unwrap_or(false)
                    || p["mute"].as_bool().unwrap_or(false),
                deafened: p["voice_state"]["deaf"].as_bool().unwrap_or(false)
                    || p["voice_state"]["self_deaf"].as_bool().unwrap_or(false),
            }
        })
        .collect();
    Some(Call {
        channel_id: text(channel, "id"),
        channel: text(channel, "name"),
        participants,
        muted: settings["mute"].as_bool().unwrap_or(false),
        deafened: settings["deaf"].as_bool().unwrap_or(false),
        can_control,
    })
}
pub fn message(channel: &str, m: &Value, live: bool) -> Option<Message> {
    snowflake(channel).ok()?;
    let id = text(m, "id").parse::<u64>().ok()?;
    let blocked = m["blocked"] == true;
    Some(Message {
        id: id.to_string(),
        channel_id: channel.into(),
        author: if blocked {
            "Discord".into()
        } else {
            m["author"]["global_name"]
                .as_str()
                .or(m["author"]["username"].as_str())
                .unwrap_or("Discord")
                .chars()
                .take(100)
                .collect()
        },
        content: preview(m),
        author_id: text(&m["author"], "id"),
        avatar: if blocked {
            String::new()
        } else {
            avatar(&m["author"])
        },
        received: (id >> 22) / 1000 + 1420070400,
        unread: live,
        image: None,
    })
}
pub fn form(fields: &[(&str, &str)]) -> Vec<u8> {
    fn encode(s: &str) -> String {
        s.bytes()
            .map(|b| {
                if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                    (b as char).to_string()
                } else {
                    format!("%{b:02X}")
                }
            })
            .collect()
    }
    fields
        .iter()
        .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
        .collect::<Vec<_>>()
        .join("&")
        .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fragmented_and_coalesced_frames_and_oversize() {
        let a = frame(1, br#"{"evt":"READY"}"#).unwrap();
        let b = frame(3, b"ping").unwrap();
        let mut decoder = Decoder::default();
        assert!(decoder.push(&a[..3]).unwrap().is_empty());
        assert!(decoder.push(&a[3..10]).unwrap().is_empty());
        let mut rest = a[10..].to_vec();
        rest.extend(b);
        assert_eq!(
            decoder.push(&rest).unwrap(),
            vec![(1, br#"{"evt":"READY"}"#.to_vec()), (3, b"ping".to_vec())]
        );
        let mut invalid = vec![0; 4];
        invalid.extend(((MAX_FRAME + 1) as u32).to_le_bytes());
        assert!(decoder.push(&invalid).is_err());
    }
    #[test]
    fn previews_and_grouping() {
        assert_eq!(preview(&json!({"embeds":[{}]})), "Shared a link");
        assert_eq!(preview(&json!({"attachments":[{}]})), "Attachment");
        assert_eq!(preview(&json!({"content":"👋"})), "👋");
        assert_eq!(
            preview(&json!({"blocked":true,"content":"private"})),
            "Preview hidden"
        );
        let mut toasts = Toasts::default();
        for id in [2, 1] {
            toasts.update(&json!({"kind":"added","id":id,"card":{"title":"Ada","body":"Hello","appId":"com.squirrel.Discord.Discord"}}).to_string());
        }
        assert_eq!(toasts.grouped().len(), 1);
        assert_eq!(toasts.grouped()[0].id, "2");
        toasts.update(r#"{"kind":"removed","id":2}"#);
        assert_eq!(toasts.grouped()[0].id, "1");
    }
    #[test]
    fn voice_states_keep_speaking_and_control_grants() {
        let channel = json!({"id":"42","name":"Design room","voice_states":[{"user":{"id":"7","username":"Alex"},"voice_state":{"self_mute":true,"deaf":false}}]});
        let old = Call {
            channel_id: "42".into(),
            participants: vec![Participant {
                id: "7".into(),
                speaking: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        let call = parse_call(&channel, &json!({"deaf":true}), false, Some(&old)).unwrap();
        assert!(call.participants[0].speaking && call.participants[0].muted && call.deafened);
        assert!(!call.can_control);
        assert!(parse_call(&Value::Null, &json!({}), true, None).is_none());
    }
}
