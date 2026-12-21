//! Scripted peer for the real component. Consume the broker queues in memory,
//! never start a pipe thread, issue HTTP, or dispatch launch effects.
use crate::runtime::exports::glaze::plugin::lifecycle::{Action, Event, FaceOpen};
use crate::runtime::glaze::plugin::{
    http::{Reply, Response},
    pipes::PipeEvent,
    types::SizeClass,
};
use crate::{
    caps,
    runtime::{Effect, Instance, Manifest, Runtime},
};
use serde_json::{Value, json};
use std::path::PathBuf;

fn view(effects: &[Effect]) -> String {
    effects
        .iter()
        .filter_map(|e| {
            if let Effect::View(_, f) = e {
                Some(serde_json::to_string(f).unwrap())
            } else {
                None
            }
        })
        .collect()
}
fn act(name: &str) -> Event {
    Event::Action(Action {
        instance: "main".into(),
        action: name.into(),
        value: None,
    })
}
fn open() -> Event {
    Event::Open(FaceOpen {
        instance: "main".into(),
        face: "main".into(),
        size: SizeClass::Large,
        settings: json!({"clientId":"12345"}).to_string(),
    })
}
fn reply(id: u64, body: Vec<u8>) -> Event {
    Event::Http(Reply {
        id,
        outcome: Ok(Response {
            status: 200,
            headers: vec![],
            body,
        }),
    })
}
fn token(effects: &[Effect], refresh: bool) -> Event {
    let (id, form) = effects
        .iter()
        .find_map(|e| match e {
            Effect::Fetch {
                id,
                url,
                body: Some(bytes),
                method: "POST",
                ..
            } if url == "https://discord.com/api/oauth2/token" => {
                Some((*id, String::from_utf8_lossy(bytes)))
            }
            _ => None,
        })
        .expect("OAuth exchange");
    assert!(!form.contains("client_secret"));
    if refresh {
        assert!(form.contains("refresh_token=rotating"));
    } else {
        assert!(form.contains("code_verifier=") && form.contains("code=synthetic%26code"));
    }
    reply(
        id,
        json!({"access_token":"fixture-only","refresh_token":"rotating","expires_in":3600})
            .to_string()
            .into_bytes(),
    )
}

struct Peer {
    id: u64,
}
impl Peer {
    fn from(effects: &[Effect]) -> Self {
        let id = effects
            .iter()
            .find_map(|e| match e {
                Effect::Pipe { id, name } if name == "discord-ipc-0" => Some(*id),
                _ => None,
            })
            .expect("pipe");
        Self { id }
    }
    fn read(&self, guest: &Instance, op: u32) -> Value {
        let bytes = guest
            .store
            .data()
            .conn(self.id)
            .unwrap()
            .take_frame()
            .expect("outgoing frame");
        assert_eq!(u32::from_le_bytes(bytes[..4].try_into().unwrap()), op);
        assert_eq!(
            u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize,
            bytes.len() - 8
        );
        serde_json::from_slice(&bytes[8..]).unwrap()
    }
    fn command(&self, guest: &Instance, cmd: &str) -> Value {
        let req = self.read(guest, 1);
        assert_eq!(req["cmd"], cmd);
        req
    }
    fn send(&self, value: Value) -> Event {
        let body = serde_json::to_vec(&value).unwrap();
        let mut bytes = 1u32.to_le_bytes().to_vec();
        bytes.extend((body.len() as u32).to_le_bytes());
        bytes.extend(body);
        Event::Pipe(PipeEvent::Data((self.id, bytes)))
    }
    fn answer(&self, req: &Value, data: Value) -> Event {
        self.send(json!({"nonce":req["nonce"],"cmd":req["cmd"],"data":data}))
    }
    fn ready(&self, g: &mut Instance) -> anyhow::Result<()> {
        assert_eq!(self.read(g, 0)["v"], 1);
        g.event(&self.send(json!({"evt":"READY"})))?;
        Ok(())
    }
    fn auth(&self, g: &mut Instance) -> anyhow::Result<Vec<Effect>> {
        let auth = self.command(g, "AUTHENTICATE");
        assert_eq!(auth["args"]["access_token"], "fixture-only");
        g.event(&self.answer(&auth,json!({"user":{"id":"71"},"scopes":["rpc","identify","rpc.voice.read","rpc.voice.write","rpc.notifications.read","messages.read"]})))
    }
    fn subscriptions(&self, g: &Instance, cmd: &str, count: usize, channel: Option<&str>) {
        for _ in 0..count {
            let req = self.command(g, cmd);
            assert_eq!(req["args"]["channel_id"].as_str(), channel);
        }
    }
    fn call(&self, g: &mut Instance, id: &str) -> anyhow::Result<()> {
        let channel = self.command(g, "GET_SELECTED_VOICE_CHANNEL");
        let settings = self.command(g, "GET_VOICE_SETTINGS");
        g.event(&self.answer(&channel,json!({"id":id,"name":"Design","voice_states":[{"user":{"id":"11","username":"Alex"}}]})))?;
        g.event(&self.answer(&settings, json!({"mute":false,"deaf":false})))?;
        Ok(())
    }
}
struct Cleanup(String);
impl Drop for Cleanup {
    fn drop(&mut self) {
        for key in ["rpc-access", "rpc-refresh"] {
            let _ = caps::secret_remove(&self.0, key);
        }
    }
}

#[test]
fn discord_wasm_scripted_pipe() -> anyhow::Result<()> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins/discord");
    let mut manifest = Manifest::load(&dir)?;
    manifest.id = format!("discord-test-{}", std::process::id());
    let _cleanup = Cleanup(manifest.id.clone());
    let scratch = std::env::temp_dir().join(&manifest.id);
    let runtime = Runtime::new(scratch.join("cache"), scratch.join("data"))?;
    if let Ok(path) = std::env::var("GLAZE_DISCORD_LEGACY_WASM") {
        let old = wasmtime::component::Component::from_file(&runtime.engine, path)?;
        runtime.validate_component(&old)?;
    }
    if let Ok(path) = std::env::var("GLAZE_DISCORD_TEST_WASM") {
        manifest.component = path;
    }
    let (component, _) = runtime.component(&manifest, &dir)?;
    let mut g = runtime.instantiate(&manifest, &component, None)?;
    let effects = g.event(&open())?;
    assert!(
        !effects
            .iter()
            .any(|e| matches!(e, Effect::Pipe { .. } | Effect::Fetch { .. }))
    );
    let toast = |title: &str, body: &str| {
        Event::Notification(json!({"kind":"added","id":7,"card":{"id":7,"appId":"com.squirrel.Discord.Discord","title":title,"body":body}}).to_string())
    };
    assert!(view(&g.event(&toast("Ada", "Hello"))?).contains("Hello"));
    let hidden = view(&g.event(&toast("Notification", ""))?);
    assert!(hidden.contains("Preview hidden") && !hidden.contains("Hello"));
    assert!(
        g.event(&act("open"))?
            .iter()
            .any(|e| matches!(e,Effect::Launch(t) if t.starts_with("discord://")))
    );
    let peer = Peer::from(&g.event(&act("authorize"))?);
    peer.ready(&mut g)?;
    let req = peer.command(&g, "AUTHORIZE");
    assert_eq!(req["args"]["code_challenge_method"], "S256");
    assert_eq!(req["args"]["code_challenge"].as_str().unwrap().len(), 43);
    let denied =
        g.event(&peer.send(json!({"nonce":req["nonce"],"evt":"ERROR","data":{"code":4006}})))?;
    assert!(
        view(&denied).contains("Discord hasn't approved this app yet.") && view(&denied).contains("Preview hidden")
    );

    let p = Peer::from(&g.event(&act("authorize"))?);
    p.ready(&mut g)?;
    let authorize = p.command(&g, "AUTHORIZE");
    assert_ne!(
        authorize["args"]["code_challenge"],
        req["args"]["code_challenge"]
    );
    let exchange = g.event(&p.answer(&authorize, json!({"code":"synthetic&code"})))?;
    g.event(&token(&exchange, false))?;
    let connected = p.auth(&mut g)?;
    assert!(
        connected
            .iter()
            .any(|e| matches!(e,Effect::After(id,_) if id=="renew"))
    );
    p.subscriptions(&g, "SUBSCRIBE", 3, None);
    p.call(&mut g, "7")?;
    p.subscriptions(&g, "SUBSCRIBE", 5, Some("7"));
    let mut timers = 0;
    for evt in ["SPEAKING_START", "SPEAKING_STOP", "SPEAKING_START"] {
        let effects = g.event(&p.send(json!({"evt":evt,"data":{"user_id":"11"}})))?;
        timers += effects
            .iter()
            .filter(|e| matches!(e,Effect::After(id,_) if id=="speech"))
            .count();
        assert!(view(&effects).is_empty());
    }
    assert_eq!(timers, 1);
    assert!(view(&g.event(&Event::Timer("speech".into()))?).contains(r#""speaking":true"#));
    g.event(&p.send(json!({"evt":"VOICE_CHANNEL_SELECT","data":{"channel_id":"8"}})))?;
    p.call(&mut g, "8")?;
    for _ in 0..5 {
        p.subscriptions(&g, "UNSUBSCRIBE", 1, Some("7"));
        p.subscriptions(&g, "SUBSCRIBE", 1, Some("8"));
    }
    let incoming = |channel: &str, id: &str, message: Value| {
        p.send(json!({"evt":"NOTIFICATION_CREATE","data":{"channel_id":channel,"message":{"id":id,"author":{"id":"99","username":"Ada","avatar":"abc"},"content":message}}}))
    };
    let effects = g.event(&incoming("42", "111", json!("👋")))?;
    assert!(view(&effects).contains("👋") && !view(&effects).contains(r#""speaking":true"#));
    let image = effects
        .iter()
        .find_map(|e| match e {
            Effect::Fetch { id, url, .. }
                if url.starts_with("https://cdn.discordapp.com/avatars/99/abc.png") =>
            {
                Some(*id)
            }
            _ => None,
        })
        .unwrap();
    // One opaque synthetic pixel, decoded and resized by the guest.
    let png = vec![
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6,
        0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 40, 72, 8, 248, 15,
        0, 4, 132, 2, 32, 46, 7, 135, 19, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];
    let portrait = view(&g.event(&reply(image, png))?);
    assert!(
        portrait
            .split(r#""image":"#)
            .skip(1)
            .any(|s| s.starts_with(|c: char| c.is_ascii_digit())),
        "missing image: {portrait}"
    );
    p.subscriptions(&g, "SUBSCRIBE", 1, Some("42"));
    g.event(&act("pin:42"))?;
    g.event(&incoming("43", "112", json!("Hello")))?;
    p.subscriptions(&g, "SUBSCRIBE", 1, Some("43"));
    g.event(&act("pin:43"))?;
    g.event(&act("unpin:42"))?;
    g.event(&act("pin:42"))?;
    let embeds=g.event(&p.send(json!({"evt":"MESSAGE_CREATE","data":{"channel_id":"42","message":{"id":"113","author":{"id":"99","username":"Ada"},"embeds":[{}]}}})))?;
    assert!(view(&embeds).contains("Shared a link"));
    let attachments=g.event(&p.send(json!({"evt":"MESSAGE_CREATE","data":{"channel_id":"42","message":{"id":"114","author":{"id":"99","username":"Ada"},"attachments":[{}]}}})))?;
    assert!(view(&attachments).contains("Attachment"));
    g.event(&act("open:42"))?;
    let select = p.command(&g, "SELECT_TEXT_CHANNEL");
    assert_eq!(select["args"]["channel_id"], "42");
    let selected = view(&g.event(&p.answer(&select, Value::Null))?);
    assert_eq!(
        selected.matches(r#""unread":true"#).count(),
        1,
        "only the other pin is unread"
    );
    for (action, cmd, args) in [
        ("mute", "SET_VOICE_SETTINGS", json!({"mute":true})),
        ("deafen", "SET_VOICE_SETTINGS", json!({"deaf":true})),
        ("leave", "SELECT_VOICE_CHANNEL", json!({"channel_id":null})),
    ] {
        g.event(&act(action))?;
        let control = p.command(&g, cmd);
        assert_eq!(control["args"], args);
        g.event(&p.answer(&control, Value::Null))?;
        p.call(&mut g, "8")?;
    }
    // Renewing a live grant must not subscribe twice.
    let refresh = g.event(&Event::Timer("renew".into()))?;
    g.event(&token(&refresh, true))?;
    p.auth(&mut g)?;
    assert!(g.store.data().conn(p.id).unwrap().take_frame().is_none());
    let saved = String::from_utf8(g.save()?)?;
    for sensitive in ["fixture-only", "rotating", "Hello", "Attachment", "Ada"] {
        assert!(!saved.contains(sensitive));
    }
    let mut state: Value = serde_json::from_str(&saved)?;
    assert_eq!(state["pins"], json!(["43", "42"]));
    let closed = g.event(&Event::Pipe(PipeEvent::Closed(p.id)))?;
    assert!(
        closed
            .iter()
            .any(|e| matches!(e,Effect::After(id,_) if id=="retry"))
    );
    let resumed = Peer::from(&g.event(&Event::Timer("retry".into()))?);
    resumed.ready(&mut g)?;
    resumed.auth(&mut g)?;
    resumed.subscriptions(&g, "SUBSCRIBE", 3, None);
    resumed.call(&mut g, "9")?;
    resumed.subscriptions(&g, "SUBSCRIBE", 1, Some("42"));
    let history = resumed.command(&g, "GET_CHANNEL");
    let restored=g.event(&resumed.answer(&history,json!({"id":"42","messages":[{"id":"120","author":{"id":"99","username":"Ada"},"content":"Recovered"}]})))?;
    assert!(view(&restored).contains("Recovered"));
    drop(g);
    state["expiry"] = 1.into();
    let mut g = runtime.instantiate(&manifest, &component, Some(serde_json::to_vec(&state)?))?;
    let expired = Peer::from(&g.event(&open())?);
    expired.read(&g, 0);
    let refresh = g.event(&expired.send(json!({"evt":"READY"})))?;
    g.event(&token(&refresh, true))?;
    let auth = expired.command(&g, "AUTHENTICATE");
    g.event(&expired.answer(
        &auth,
        json!({"user":{"id":"71"},"scopes":["rpc","rpc.voice.read"]}),
    ))?;
    expired.subscriptions(&g, "SUBSCRIBE", 2, None);
    expired.call(&mut g, "7")?;
    expired.subscriptions(&g, "SUBSCRIBE", 5, Some("7"));
    assert!(view(&g.event(&act("mute"))?).contains("Call is read only"));
    assert!(
        g.store
            .data()
            .conn(expired.id)
            .unwrap()
            .take_frame()
            .is_none()
    );
    g.event(&act("forget"))?;
    assert!(
        caps::secret_get(&manifest.id, "rpc-refresh")
            .map_err(anyhow::Error::msg)?
            .is_none()
    );
    Ok(())
}
