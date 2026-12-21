//! One-time compatibility for Discord's old widget settings and Credential Manager targets.
use glaze_integrations::credentials;
use glaze_widgets::{faces, layout::Layout};
use serde_json::json;

pub(super) fn migrate(layout: &mut Layout) -> bool {
    if !faces::face_installed("discord--main") { return false; }
    let config = crate::integrations::config().discord;
    let mut changed = false;
    for instance in &mut layout.instances {
        if !matches!(instance.widget.as_str(), "discord" | "discord--main" | "discord--chats" | "discord--call") {
            continue;
        }
        changed |= clean(&mut instance.settings);
        if instance.widget == "discord" && !config.client_id.is_empty()
            && let serde_json::map::Entry::Vacant(entry) = instance.settings.entry("clientId")
        {
            entry.insert(json!(config.client_id));
            changed = true;
        }
    }
    // Retire only the known obsolete targets. Never read or copy a bot credential.
    for key in ["discord/bot", "plugin/discord/bot", "discord/client-secret", "plugin/discord/client-secret"] {
        let _ = credentials::remove(key);
    }
    changed
}

fn clean(options: &mut serde_json::Map<String, serde_json::Value>) -> bool {
    let before = options.len();
    for key in ["bot", "botToken", "bot-token", "clientSecret", "client-secret", "channelIds", "rpc", "voiceControls"] {
        options.remove(key);
    }
    options.len() != before
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discord_drops_obsolete_options_once() {
        let mut options = json!({"clientId":"42","botToken":"obsolete","channelIds":"1,2","rpc":true,"unrelated":42});
        assert!(clean(options.as_object_mut().unwrap()));
        assert_eq!(options, json!({"clientId":"42","unrelated":42}));
        assert!(!clean(options.as_object_mut().unwrap()));
    }
}
