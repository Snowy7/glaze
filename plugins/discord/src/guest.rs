use crate::{
    avatars::Avatars,
    faces::{self, Kind},
    model::{self, Call, Config, Decoder, Message, Saved, Toasts},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use glaze_plugin_sdk::guest::{
    self, Event, FaceOpen, Plugin, SizeClass, events, http, launch, pipes, secrets, timers, ui,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::{SystemTime, UNIX_EPOCH},
};

const DENIED: &str = "Access denied";
const REDIRECT: &str = "http://localhost";
const SCOPES: [&str; 6] = [
    "identify",
    "rpc",
    "rpc.voice.read",
    "rpc.voice.write",
    "rpc.notifications.read",
    "messages.read",
];

#[derive(PartialEq)]
enum Rpc {
    Authorize,
    Authenticate,
    Channel,
    Settings,
    Control,
    Subscribe,
    History(String),
    Select(String),
}
#[derive(Default)]
struct Discord {
    config: Config,
    saved: Saved,
    faces: BTreeMap<String, (Kind, bool)>,
    pipe: Option<u64>,
    decoder: Decoder,
    nonce: u64,
    rpc: BTreeMap<String, Rpc>,
    verifier: Option<String>,
    exchange_id: Option<u64>,
    authorizing: bool,
    connected: bool,
    retry: u32,
    can_control: bool,
    read_messages: bool,
    call: Option<Call>,
    channel: Value,
    voice_settings: Value,
    refresh_pending: bool,
    speaking_pending: bool,
    watching: BTreeSet<String>,
    messages: Vec<Message>,
    notifications: Toasts,
    avatars: Avatars,
    notice: Option<String>,
}
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}
fn secret(key: &str) -> Result<String, String> {
    secrets::get(key)
        .ok()
        .flatten()
        .filter(|v| !v.is_empty())
        .ok_or_else(|| "Connect again".into())
}
impl Discord {
    fn draw(&mut self) {
        if self.faces.is_empty() {
            return;
        }
        self.speaking_pending = false;
        let now = now();
        let toasts = self.notifications.grouped();
        let participants = self
            .call
            .iter()
            .flat_map(|call| call.participants.iter().take(16))
            .map(|p| p.avatar.as_str());
        self.avatars
            .sync(participants.chain(self.messages.iter().map(|m| m.avatar.as_str())));
        if let Some(call) = &mut self.call {
            for p in &mut call.participants {
                p.image = self.avatars.image(&p.avatar);
            }
        }
        for m in &mut self.messages {
            m.image = self.avatars.image(&m.avatar);
        }
        let messages =
            if self.connected && (!self.messages.is_empty() || !self.saved.pins.is_empty()) {
                &self.messages
            } else {
                &toasts
            };
        for (instance, &(kind, small)) in &self.faces {
            ui::set_view(
                instance,
                faces::face(
                    faces::Context {
                        call: self.call.as_ref(),
                        messages,
                        pins: &self.saved.pins,
                        connected: self.connected,
                        can_connect: !self.config.client_id.is_empty(),
                        saved_login: self.saved.expiry != 0,
                        connecting: !self.connected && self.pipe.is_some(),
                        busy: self.rpc.values().any(|r| *r == Rpc::Control),
                        notice: self.notice.as_deref(),
                        now,
                    },
                    kind,
                    small,
                ),
            );
        }
        // Wake only at an actual change of a relative time label.
        let pins = &self.saved.pins;
        let full = self.faces.values().any(|(k, small)| *k != Kind::Call && !*small);
        let latest = self.faces.values().any(|(k, small)| {
            *small && *k != Kind::Call && (!self.connected || pins.is_empty() || (*k == Kind::Main && self.call.is_some()))
        });
        if let Some(delay) = messages
                .iter()
                .enumerate()
                .filter(|(i, m)| {
                    m.received != 0 && ((*i == 0 && latest) || (full && !pins.contains(&m.channel_id)))
                })
                .map(|(_, m)| {
                    let age = now.saturating_sub(m.received);
                    let step = match age {
                        0..3600 => 60,
                        3600..86400 => 3600,
                        _ => 86400,
                    };
                    step - age % step
                })
                .min()
        {
            timers::after("age", delay as u32 * 1000);
        }
    }
    fn open(&mut self, open: FaceOpen) -> Result<(), String> {
        let first = self.faces.is_empty();
        let kind = match open.face.as_str() {
            "call" => Kind::Call,
            "chats" => Kind::Chats,
            _ => Kind::Main,
        };
        let config = Config::parse(&guest::settings(&open));
        self.faces
            .insert(open.instance, (kind, matches!(open.size, SizeClass::Small)));
        let config = config?;
        // All faces share a session. Adding or resizing a blank face must not sign it out.
        if config.client_id.is_empty() && self.faces.len() > 1 && !self.config.client_id.is_empty()
        {
            return Ok(());
        }
        if config != self.config {
            self.disconnect();
            self.config = config;
            self.notice = None;
        } else if !first {
            return Ok(());
        }
        if self.saved.client_id == self.config.client_id
            && !self.config.client_id.is_empty()
            && self.saved.expiry != 0
        {
            self.connect(false)?;
        }
        Ok(())
    }
    fn disconnect(&mut self) {
        if let Some(id) = self.pipe.take() {
            pipes::close(id);
        }
        for nonce in self.rpc.keys() {
            timers::cancel(&format!("rpc:{nonce}"));
        }
        for id in ["ready", "renew", "retry", "speech", "age"] {
            timers::cancel(id);
        }
        self.rpc.clear();
        self.decoder = Decoder::default();
        self.connected = false;
        self.authorizing = false;
        self.verifier = None;
        self.exchange_id = None;
        self.channel = Value::Null;
        self.voice_settings = Value::Null;
        self.call = None;
        self.refresh_pending = false;
        self.speaking_pending = false;
        self.watching.clear();
        self.messages.clear();
        self.avatars.sync(std::iter::empty());
    }
    fn connect(&mut self, authorize: bool) -> Result<(), String> {
        self.disconnect();
        model::snowflake(&self.config.client_id).map_err(|_| "Set application ID")?;
        self.authorizing = authorize;
        self.notice = None;
        self.pipe = Some(pipes::open("discord-ipc-0").map_err(|_| "Open Discord")?);
        self.write(
            0,
            &serde_json::to_vec(&json!({"v":1,"client_id":self.config.client_id})).unwrap(),
        )?;
        timers::after("ready", 5000);
        Ok(())
    }
    fn closed(&mut self) {
        let auto = !self.authorizing && self.saved.expiry != 0;
        self.disconnect();
        self.notice = Some("Open Discord".into());
        if auto && self.retry < 6 && !self.faces.is_empty() {
            timers::after("retry", 1000 << self.retry);
            self.retry += 1;
        }
    }
    fn write(&self, op: u32, payload: &[u8]) -> Result<(), String> {
        pipes::write(
            self.pipe.ok_or("Disconnected")?,
            &model::frame(op, payload)?,
        )
        .map_err(|_| "Disconnected".into())
    }
    fn request(
        &mut self,
        kind: Rpc,
        command: &str,
        args: Value,
        event: Option<&str>,
    ) -> Result<(), String> {
        if self.rpc.len() >= 96 {
            return Err("Discord is busy".into());
        }
        self.nonce += 1;
        let nonce = self.nonce.to_string();
        let mut payload = json!({"cmd":command,"args":args,"nonce":nonce});
        if let Some(event) = event {
            payload["evt"] = json!(event);
        }
        self.write(1, &serde_json::to_vec(&payload).unwrap())?;
        timers::after(
            &format!("rpc:{nonce}"),
            if kind == Rpc::Authorize {
                180000
            } else {
                10000
            },
        );
        self.rpc.insert(nonce, kind);
        Ok(())
    }
    fn ready(&mut self) -> Result<(), String> {
        timers::cancel("ready");
        if self.authorizing {
            let mut random = [0; 32];
            getrandom::getrandom(&mut random).map_err(|_| "No secure random")?;
            let verifier = URL_SAFE_NO_PAD.encode(random);
            let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
            self.verifier = Some(verifier);
            self.request(
                Rpc::Authorize,
                "AUTHORIZE",
                json!({"client_id":self.config.client_id,"scope":SCOPES,
                "code_challenge":challenge,"code_challenge_method":"S256"}),
                None,
            )
        } else if self.saved.expiry <= now() + 60 {
            self.exchange(None)
        } else {
            self.authenticate()
        }
    }
    fn exchange(&mut self, code: Option<&str>) -> Result<(), String> {
        let credential = if code.is_some() {
            self.verifier.take().ok_or("Connect again")?
        } else {
            secret("rpc-refresh")?
        };
        let mut fields = vec![("client_id", self.config.client_id.as_str())];
        if let Some(code) = code {
            fields.extend([
                ("grant_type", "authorization_code"),
                ("code", code),
                ("code_verifier", credential.as_str()),
                ("redirect_uri", REDIRECT),
            ]);
        } else {
            fields.extend([
                ("grant_type", "refresh_token"),
                ("refresh_token", credential.as_str()),
            ]);
        }
        self.exchange_id = Some(
            http::fetch(&http::Request {
                method: http::Method::Post,
                url: "https://discord.com/api/oauth2/token".into(),
                headers: vec![http::Header {
                    name: "Content-Type".into(),
                    value: "application/x-www-form-urlencoded".into(),
                }],
                body: Some(model::form(&fields)),
                timeout_ms: Some(15000),
            })
            .map_err(|_| "Connect again")?,
        );
        Ok(())
    }
    fn token(&mut self, reply: http::Reply) -> Result<(), String> {
        self.exchange_id = None;
        let response = reply.outcome.map_err(|_| "Connect again")?;
        if response.status != 200 || response.body.len() > 16384 {
            return Err(DENIED.into());
        }
        let value: Value = serde_json::from_slice(&response.body).map_err(|_| "Connect again")?;
        let access = value["access_token"].as_str().ok_or("Connect again")?;
        if let Some(refresh) = value["refresh_token"].as_str() {
            secrets::set("rpc-refresh", refresh).map_err(|_| "Cannot save login")?;
        } else if self.authorizing {
            let _ = secrets::remove("rpc-refresh");
        }
        secrets::set("rpc-access", access).map_err(|_| "Cannot save login")?;
        self.saved.client_id = self.config.client_id.clone();
        self.saved.expiry = now() + value["expires_in"].as_u64().unwrap_or(3600).min(30 * 86400);
        self.authenticate()
    }
    fn authenticate(&mut self) -> Result<(), String> {
        self.request(
            Rpc::Authenticate,
            "AUTHENTICATE",
            json!({"access_token":secret("rpc-access")?}),
            None,
        )
    }
    fn subscribe(&mut self, event: &str, channel: Option<&str>, on: bool) -> Result<(), String> {
        self.request(
            Rpc::Subscribe,
            if on { "SUBSCRIBE" } else { "UNSUBSCRIBE" },
            channel.map_or(json!({}), |id| json!({"channel_id":id})),
            Some(event),
        )
    }
    fn authenticated(&mut self, data: &Value) -> Result<(), String> {
        let granted = |scope: &str| {
            data["scopes"]
                .as_array()
                .is_some_and(|a| a.iter().any(|s| s == scope))
        };
        if !granted("rpc") {
            return Err(DENIED.into());
        }
        let account = model::text(&data["user"], "id");
        model::snowflake(&account)?;
        if self.connected && account == self.saved.account {
            // A refresh on the same pipe keeps the existing subscriptions.
            self.can_control = granted("rpc.voice.write");
            if let Some(call) = &mut self.call {
                call.can_control = self.can_control;
            }
            self.renew_later();
            return Ok(());
        }
        if account != self.saved.account {
            self.saved.pins.clear();
            self.saved.recent.clear();
            self.saved.account = account;
            self.messages.clear();
        }
        self.retry = 0;
        self.authorizing = false;
        self.connected = true;
        self.notice = None;
        self.can_control = granted("rpc.voice.write");
        self.read_messages = granted("messages.read");
        if granted("rpc.notifications.read") {
            self.subscribe("NOTIFICATION_CREATE", None, true)?;
        } else {
            self.notice = Some("Alerts unavailable".into());
        }
        if granted("rpc.voice.read") {
            for event in ["VOICE_CHANNEL_SELECT", "VOICE_SETTINGS_UPDATE"] {
                self.subscribe(event, None, true)?;
            }
            self.refresh_call()?;
        } else {
            self.notice = Some("Voice unavailable".into());
        }
        self.renew_later();
        self.sync_chats()
    }
    fn renew_later(&self) {
        let delay = self.saved.expiry.saturating_sub(now());
        timers::after(
            "renew",
            delay.saturating_sub(60.min(delay / 2)).max(1) as u32 * 1000,
        );
    }
    fn sync_chats(&mut self) -> Result<(), String> {
        if !self.read_messages {
            return Ok(());
        }
        let wanted: BTreeSet<_> = self
            .saved
            .pins
            .iter()
            .chain(&self.saved.recent)
            .filter(|id| model::snowflake(id).is_ok())
            .cloned()
            .collect();
        for id in self
            .watching
            .difference(&wanted)
            .cloned()
            .collect::<Vec<_>>()
        {
            self.subscribe("MESSAGE_CREATE", Some(&id), false)?;
        }
        for id in wanted
            .difference(&self.watching)
            .cloned()
            .collect::<Vec<_>>()
        {
            self.subscribe("MESSAGE_CREATE", Some(&id), true)?;
            if !self.messages.iter().any(|m| m.channel_id == id) {
                self.request(
                    Rpc::History(id.clone()),
                    "GET_CHANNEL",
                    json!({"channel_id":id}),
                    None,
                )?;
            }
        }
        self.watching = wanted;
        Ok(())
    }
    fn incoming(&mut self, data: &Value) -> Result<(), String> {
        let id = model::text(data, "channel_id");
        let msg = data.get("message").unwrap_or(data);
        if let Some(m) =
            model::message(&id, msg, true).filter(|m| m.author_id != self.saved.account)
        {
            model::upsert(&mut self.messages, m);
            self.saved.recent.retain(|i| i != &id);
            self.saved.recent.insert(0, id);
            self.saved.recent.truncate(model::MAX_RECENT);
            self.sync_chats()?;
        }
        Ok(())
    }
    fn refresh_call(&mut self) -> Result<(), String> {
        if !self.connected {
            return Ok(());
        }
        if !self
            .rpc
            .values()
            .any(|r| *r == Rpc::Channel || *r == Rpc::Settings)
        {
            self.request(Rpc::Channel, "GET_SELECTED_VOICE_CHANNEL", json!({}), None)?;
            self.request(Rpc::Settings, "GET_VOICE_SETTINGS", json!({}), None)?;
        } else {
            self.refresh_pending = true;
        }
        Ok(())
    }
    fn update_call(&mut self) -> Result<(), String> {
        let call = model::parse_call(
            &self.channel,
            &self.voice_settings,
            self.can_control,
            self.call.as_ref(),
        );
        let old = self.call.as_ref().map(|c| c.channel_id.clone());
        let new = call.as_ref().map(|c| c.channel_id.clone());
        if old != new {
            for event in [
                "VOICE_STATE_CREATE",
                "VOICE_STATE_UPDATE",
                "VOICE_STATE_DELETE",
                "SPEAKING_START",
                "SPEAKING_STOP",
            ] {
                if let Some(old) = &old {
                    self.subscribe(event, Some(old), false)?;
                }
                if let Some(new) = &new {
                    self.subscribe(event, Some(new), true)?;
                }
            }
        }
        self.call = call;
        Ok(())
    }
    fn response(&mut self, kind: Rpc, data: &Value) -> Result<(), String> {
        match kind {
            Rpc::Authorize => self.exchange(Some(data["code"].as_str().ok_or(DENIED)?))?,
            Rpc::Authenticate => self.authenticated(data)?,
            Rpc::Channel | Rpc::Settings => {
                if kind == Rpc::Channel {
                    self.channel = data.clone();
                } else {
                    self.voice_settings = data.clone();
                }
                self.update_call()?;
                if self.refresh_pending
                    && !self
                        .rpc
                        .values()
                        .any(|r| matches!(r, Rpc::Channel | Rpc::Settings))
                {
                    self.refresh_pending = false;
                    self.refresh_call()?;
                }
            }
            Rpc::Control => self.refresh_call()?,
            Rpc::Subscribe => {}
            Rpc::Select(id) => {
                if let Some(m) = self.messages.iter_mut().find(|m| m.channel_id == id) {
                    m.unread = false;
                }
            }
            Rpc::History(id) => {
                if self.watching.contains(&id)
                    && data["id"] == id
                    && let Some(m) = data["messages"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|v| model::message(&id, v, false))
                        .filter(|m| m.author_id != self.saved.account)
                        .max_by_key(|m| m.id.parse::<u64>().unwrap_or(0))
                {
                    model::upsert(&mut self.messages, m);
                }
            }
        }
        Ok(())
    }
    fn rpc_frame(&mut self, value: Value) -> Result<bool, String> {
        let data = &value["data"];
        if value["evt"] == "READY" {
            self.ready()?;
            return Ok(false);
        }
        if let Some(nonce) = value["nonce"].as_str() {
            let Some(kind) = self.rpc.remove(nonce) else {
                return Ok(false);
            };
            timers::cancel(&format!("rpc:{nonce}"));
            if value["evt"] == "ERROR" {
                if matches!(kind, Rpc::Authorize | Rpc::Authenticate) {
                    return Err(DENIED.into());
                }
                self.notice = Some("Access limited".into());
            } else {
                self.response(kind, data)?;
            }
            return Ok(true);
        }
        if !self.connected {
            return Ok(false);
        }
        match value["evt"].as_str().unwrap_or("") {
            "SPEAKING_START" | "SPEAKING_STOP" => {
                if let Some(call) = &mut self.call
                    && data
                        .get("channel_id")
                        .is_none_or(|id| id == &call.channel_id)
                    && let Some(p) = call
                        .participants
                        .iter_mut()
                        .find(|p| p.id == data["user_id"])
                {
                    p.speaking = value["evt"] == "SPEAKING_START";
                    if !self.speaking_pending {
                        timers::after("speech", 75);
                        self.speaking_pending = true;
                    }
                }
                return Ok(false);
            }
            "VOICE_CHANNEL_SELECT"
            | "VOICE_STATE_CREATE"
            | "VOICE_STATE_UPDATE"
            | "VOICE_STATE_DELETE"
            | "VOICE_SETTINGS_UPDATE" => self.refresh_call()?,
            "NOTIFICATION_CREATE" | "MESSAGE_CREATE" => self.incoming(data)?,
            _ => return Ok(false),
        }
        Ok(true)
    }
    fn pipe_event(&mut self, event: pipes::PipeEvent) -> Result<bool, String> {
        let mut redraw = false;
        match event {
            pipes::PipeEvent::Data((id, bytes)) if self.pipe == Some(id) => {
                for (op, payload) in self.decoder.push(&bytes)? {
                    match op {
                        1 => {
                            redraw |= self.rpc_frame(
                                serde_json::from_slice(&payload).map_err(|_| "Invalid reply")?,
                            )?
                        }
                        2 => {
                            if !self.connected {
                                return Err(DENIED.into());
                            }
                            self.closed();
                            return Ok(true);
                        }
                        3 => self.write(4, &payload)?,
                        4 => {}
                        _ => return Err("Invalid reply".into()),
                    }
                }
            }
            pipes::PipeEvent::Closed(id) if self.pipe == Some(id) => {
                self.closed();
                redraw = true;
            }
            _ => {}
        }
        Ok(redraw)
    }
    fn action(&mut self, action: guest::Action) -> Result<(), String> {
        if !self.faces.contains_key(&action.instance) {
            return Ok(());
        }
        self.notice = None;
        let name = action.action.as_str();
        match name {
            "authorize" => {
                self.retry = 0;
                self.connect(true)?;
            }
            "forget" => {
                self.disconnect();
                self.saved = Saved::default();
                self.avatars.forget();
                for key in ["rpc-access", "rpc-refresh"] {
                    secrets::remove(key).map_err(|_| "Cannot clear login")?;
                }
            }
            "open" => launch::open("discord://-/channels/@me").map_err(|_| "Open Discord")?,
            "mute" | "deafen" | "leave" => {
                let call = self
                    .call
                    .as_ref()
                    .filter(|c| c.can_control)
                    .ok_or("Call is read only")?;
                if self.rpc.values().any(|r| *r == Rpc::Control) {
                    return Ok(());
                }
                if name == "leave" {
                    self.request(
                        Rpc::Control,
                        "SELECT_VOICE_CHANNEL",
                        json!({"channel_id":null}),
                        None,
                    )?;
                } else {
                    let args = if name == "mute" {
                        json!({"mute":!call.muted})
                    } else {
                        json!({"deaf":!call.deafened})
                    };
                    self.request(Rpc::Control, "SET_VOICE_SETTINGS", args, None)?;
                }
            }
            _ if self.connected => {
                let Some((op, id)) = name.split_once(':') else {
                    return Ok(());
                };
                let pinned = self.saved.pins.iter().position(|c| c == id);
                if pinned.is_none() && !self.messages.iter().any(|m| m.channel_id == id) {
                    return Ok(());
                }
                model::snowflake(id)?;
                match (op, pinned) {
                    ("open", _) => self.request(
                        Rpc::Select(id.into()),
                        "SELECT_TEXT_CHANNEL",
                        json!({"channel_id":id}),
                        None,
                    )?,
                    ("pin", None) => {
                        if self.saved.pins.len() >= model::MAX_PINS {
                            return Err("Eight pins maximum".into());
                        }
                        self.saved.pins.push(id.into());
                        self.sync_chats()?;
                    }
                    ("unpin", Some(i)) => {
                        self.saved.pins.remove(i);
                        self.sync_chats()?;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn handle(&mut self, event: Event) -> Result<bool, String> {
        match event {
            Event::Open(open) | Event::Resize(open) | Event::Options(open) => self.open(open)?,
            Event::Close(instance) => {
                self.faces.remove(&instance);
                if self.faces.is_empty() {
                    self.disconnect();
                }
            }
            Event::Action(action) => self.action(action)?,
            Event::Notification(payload) => self.notifications.update(&payload),
            Event::Http(reply) if self.exchange_id == Some(reply.id) => self.token(reply)?,
            Event::Http(reply) => self.avatars.reply(reply),
            Event::Pipe(event) => return self.pipe_event(event),
            Event::Timer(id) => match id.as_str() {
                "ready" if self.pipe.is_some() && !self.connected => self.closed(),
                "retry"
                    if self.pipe.is_none() && !self.faces.is_empty() && self.saved.expiry != 0 =>
                {
                    self.connect(false)?
                }
                "renew" if self.connected => self.exchange(None)?,
                "speech" if self.speaking_pending => {}
                "age" => {}
                _ => {
                    let Some(kind) = id.strip_prefix("rpc:").and_then(|n| self.rpc.remove(n))
                    else {
                        return Ok(false);
                    };
                    match kind {
                        Rpc::Authorize | Rpc::Authenticate => return Err("Connect again".into()),
                        _ => self.notice = Some("No response".into()),
                    }
                }
            },
            Event::Suspend => self.disconnect(),
            Event::Resume
                if self.saved.expiry != 0
                    && self.saved.client_id == self.config.client_id
                    && !self.faces.is_empty() =>
            {
                self.connect(false)?
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}
impl Plugin for Discord {
    fn init(&mut self, _info: &guest::InitInfo, state: Option<&[u8]>) -> Result<(), String> {
        self.saved = state
            .and_then(|b| serde_json::from_slice(b).ok())
            .unwrap_or_default();
        if self.saved.client_id.is_empty() {
            self.saved = Saved::default();
        }
        self.saved.pins.truncate(model::MAX_PINS);
        self.saved.recent.truncate(model::MAX_RECENT);
        let _ = events::subscribe(&[events::Topic::Notifications]);
        Ok(())
    }
    fn on_event(&mut self, event: Event) {
        let session = matches!(event, Event::Pipe(_) | Event::Http(_) | Event::Timer(_));
        match self.handle(event) {
            Ok(false) => return,
            Ok(true) => {}
            Err(e) => {
                if session {
                    self.disconnect();
                }
                self.notice = Some(e);
            }
        }
        self.draw();
    }
    fn save(&mut self) -> Vec<u8> {
        serde_json::to_vec(&self.saved).unwrap_or_default()
    }
}
glaze_plugin_sdk::export!(Discord);
