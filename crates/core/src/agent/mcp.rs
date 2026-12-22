//! `glaze-ctl mcp`: the tools of `glaze_agent::TOOLS` over the Model Context Protocol, on
//! standard input and output, a message a line. The agent starts it and it ends with the agent.
//!
//! It speaks the stateless protocol of 2026-07-28, where every request says its version in
//! `_meta`, and the older ones, which open with `initialize`. Which one a request is in shows on
//! the request itself, so nothing is remembered between them but the calls under way.

use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use glaze_agent::{Answer, Effect, TOOLS};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::agent::desk::{Desk, Outcome, Work};
use crate::agent::schema::CLI_VERSION;

const MODERN: &str = "2026-07-28";
/// The versions with a handshake, newest first.
const OLDER: [&str; 4] = ["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];

/// How long a call may take before it answers with a job: some agents give up after a minute.
const PATIENCE: Duration = Duration::from_secs(45);
/// How long calls go on after the agent closed our input.
const GRACE: Duration = Duration::from_secs(2);
/// How soon a cancelled call notices.
const GLANCE: Duration = Duration::from_millis(100);

const GUIDE: &str = "Glaze is the desktop on this Windows PC: wallpaper, top bar, dock, panels, widgets, and its apps for files, storage, tasks, music and photos. Changes show at once and `undo_change` takes one back. Find a setting's id with settings_find before settings_change. After changing how something looks, check with desktop_picture. For a wallpaper of your own, read wallpaper_guide, then improve it by its picture. Never free space or end programs beyond what the person asked for; Glaze asks them before it does either. An answer with a `job` is still being worked on: pass it to `wait`.";

const INVALID_REQUEST: i32 = -32600;
const NO_METHOD: i32 = -32601;
const INVALID_PARAMS: i32 = -32602;
const NO_VERSION: i32 = -32022;

struct Refusal {
    code: i32,
    message: String,
    data: Option<Value>,
}

impl Refusal {
    fn new(code: i32, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            data: None,
        }
    }
}

pub struct Server {
    desk: Desk,
    /// The calls under way, by the id of their request, and whether each was given up.
    calls: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// Long work that answered with a job, until `wait` takes it out.
    jobs: Mutex<HashMap<String, Work>>,
    next_job: AtomicU64,
    /// The agent's name from its handshake; newer ones say it with every request.
    who: Mutex<String>,
}

impl Server {
    pub fn new(desk: Desk) -> Self {
        Self {
            desk,
            calls: Mutex::default(),
            jobs: Mutex::default(),
            next_job: AtomicU64::new(1),
            who: Mutex::default(),
        }
    }

    /// Answers until the agent closes our input, then gives up what is still under way.
    pub fn run(&self, input: impl BufRead, output: impl Write + Send) {
        let output = Mutex::new(output);
        std::thread::scope(|scope| {
            for line in input.lines().map_while(Result::ok) {
                if line.trim().is_empty() {
                    continue;
                }
                let output = &output;
                let say = move |message: Value| {
                    let mut out = output.lock().expect("no writer panics");
                    // When this fails the agent is gone, and the next read ends the loop.
                    let _ = writeln!(out, "{message}").and_then(|()| out.flush());
                };
                let Ok(message) = serde_json::from_str::<Value>(&line) else {
                    say(failure(&Value::Null, Refusal::new(-32700, "not JSON")));
                    continue;
                };
                let params = message.get("params").cloned().unwrap_or(Value::Null);
                let Some(id) = message.get("id").filter(|id| !id.is_null()).cloned() else {
                    if message["method"] == "notifications/cancelled"
                        && let Some(call) = self
                            .calls
                            .lock()
                            .expect("not poisoned")
                            .get(&params["requestId"].to_string())
                    {
                        call.store(true, Ordering::Relaxed);
                    }
                    continue;
                };
                let Some(method) = message["method"].as_str().map(str::to_owned) else {
                    // An answer to a request; we never make one.
                    if message.get("result").is_none() && message.get("error").is_none() {
                        say(failure(&id, Refusal::new(INVALID_REQUEST, "no method")));
                    }
                    continue;
                };
                if method != "tools/call" {
                    say(reply(&id, self.answer(&method, &params)));
                    continue;
                }
                // Each call on its own, so that a slow one holds up neither the others nor its
                // own cancelling.
                let given_up = Arc::new(AtomicBool::new(false));
                self.calls
                    .lock()
                    .expect("not poisoned")
                    .insert(id.to_string(), given_up.clone());
                scope.spawn(move || {
                    let result = self.call(&params, &given_up);
                    self.calls
                        .lock()
                        .expect("not poisoned")
                        .remove(&id.to_string());
                    if !given_up.load(Ordering::Relaxed) {
                        say(reply(&id, result));
                    }
                });
            }
            // Whoever wrote its calls and closed the pipe still gets the quick answers.
            let until = Instant::now() + GRACE;
            while Instant::now() < until && !self.calls.lock().expect("not poisoned").is_empty() {
                std::thread::sleep(GLANCE / 10);
            }
            for call in self.calls.lock().expect("not poisoned").values() {
                call.store(true, Ordering::Relaxed);
            }
            self.jobs.lock().expect("not poisoned").clear();
        });
    }

    /// Everything but a tool call: known at once.
    fn answer(&self, method: &str, params: &Value) -> Result<Value, Refusal> {
        match method {
            "initialize" => {
                *self.who.lock().expect("not poisoned") = name(&params["clientInfo"]);
                let asked = params["protocolVersion"].as_str().unwrap_or_default();
                let version = OLDER
                    .into_iter()
                    .find(|v| *v == asked)
                    .unwrap_or(OLDER[0]);
                Ok(json!({"protocolVersion": version, "capabilities": {"tools": {}},
                    "serverInfo": this(), "instructions": GUIDE}))
            }
            "ping" => Ok(json!({})),
            "server/discover" => {
                era(params)?;
                let mut versions = vec![MODERN];
                versions.extend(OLDER);
                Ok(modern(json!({"supportedVersions": versions, "capabilities": {"tools": {}},
                    "instructions": GUIDE, "ttlMs": 3_600_000, "cacheScope": "public"})))
            }
            "tools/list" => {
                let tools: Vec<_> = TOOLS
                    .iter()
                    .map(|t| {
                        json!({"name": t.name, "title": t.title, "description": t.about, "inputSchema": (t.input)(),
                            "annotations": {"title": t.title, "readOnlyHint": t.effect == Effect::Reads,
                                "destructiveHint": t.effect == Effect::Asks, "openWorldHint": false}})
                    })
                    .collect();
                Ok(if era(params)? {
                    modern(json!({"tools": tools, "ttlMs": 3_600_000, "cacheScope": "public"}))
                } else {
                    json!({"tools": tools})
                })
            }
            _ => Err(Refusal::new(NO_METHOD, format!("no method {method}"))),
        }
    }

    fn call(&self, params: &Value, given_up: &AtomicBool) -> Result<Value, Refusal> {
        #[derive(Deserialize)]
        struct Params {
            name: String,
            #[serde(default)]
            arguments: Value,
        }
        let is_modern = era(params)?;
        let Params {
            name: tool,
            arguments,
        } = Params::deserialize(params)
            .map_err(|e| Refusal::new(INVALID_PARAMS, e.to_string()))?;
        let known = glaze_agent::tool(&tool)
            .ok_or_else(|| Refusal::new(INVALID_PARAMS, format!("no tool {tool:?}")))?;
        let who = match name(&params["_meta"]["io.modelcontextprotocol/clientInfo"]) {
            empty if empty.is_empty() => self.who.lock().expect("not poisoned").clone(),
            named => named,
        };
        let result = if known.name == "wait" {
            self.resume(arguments, given_up)
        } else {
            self.desk
                .start(known, arguments, &who)
                .and_then(|outcome| match outcome {
                    Outcome::Done(answer) => Ok(answer),
                    Outcome::Working(work) => self.follow(*work, None, given_up),
                })
        };
        // What went wrong is for the model to read and correct, so it is an answer too.
        let (content, failed) = match result {
            Ok(answer) => (content(answer), false),
            Err(error) => (
                vec![json!({"type": "text", "text": format!("{error:#}")})],
                true,
            ),
        };
        let result = json!({"content": content, "isError": failed});
        Ok(if is_modern { modern(result) } else { result })
    }

    /// Waits for work, as long as an agent will.
    fn follow(
        &self,
        mut work: Work,
        job: Option<String>,
        given_up: &AtomicBool,
    ) -> Result<Answer> {
        let until = Instant::now() + PATIENCE;
        while Instant::now() < until {
            if given_up.load(Ordering::Relaxed) {
                return Err(anyhow!("cancelled"));
            }
            if let Some(answer) = self.desk.wait(&mut work, GLANCE) {
                return answer;
            }
        }
        let job =
            job.unwrap_or_else(|| self.next_job.fetch_add(1, Ordering::Relaxed).to_string());
        let mut answer = json!({"job": job, "note": "Still being worked on. Pass the job to `wait`."});
        if let Some(so_far) = work.so_far() {
            answer["so_far"] = so_far.clone();
        }
        self.jobs.lock().expect("not poisoned").insert(job, work);
        Ok(answer.into())
    }

    fn resume(&self, arguments: Value, given_up: &AtomicBool) -> Result<Answer> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Wait {
            job: String,
            #[serde(default)]
            stop: bool,
        }
        let Wait { job, stop } = serde_json::from_value(arguments).context("wait")?;
        let work = self
            .jobs
            .lock()
            .expect("not poisoned")
            .remove(&job)
            .with_context(|| format!("There is no job {job:?}. It ends when its answer was given."))?;
        if stop {
            return Ok(json!({"stopped": job}).into());
        }
        self.follow(work, Some(job), given_up)
    }
}

/// Whether a request is in the stateless protocol, which then has to be the version we know.
fn era(params: &Value) -> Result<bool, Refusal> {
    let meta = &params["_meta"];
    let Some(version) = meta.get("io.modelcontextprotocol/protocolVersion") else {
        return Ok(false);
    };
    if meta
        .get("io.modelcontextprotocol/clientCapabilities")
        .is_none()
    {
        return Err(Refusal::new(
            INVALID_PARAMS,
            "_meta lacks io.modelcontextprotocol/clientCapabilities",
        ));
    }
    if version == MODERN {
        return Ok(true);
    }
    Err(Refusal {
        code: NO_VERSION,
        message: "Unsupported protocol version".into(),
        data: Some(json!({"supported": [MODERN], "requested": version})),
    })
}

fn modern(mut result: Value) -> Value {
    result["resultType"] = json!("complete");
    result["_meta"] = json!({"io.modelcontextprotocol/serverInfo": this()});
    result
}

fn this() -> Value {
    json!({"name": "glaze", "title": "Glaze", "version": CLI_VERSION})
}

/// What to call the agent in front of the person.
fn name(info: &Value) -> String {
    let own = info["title"].as_str().or_else(|| info["name"].as_str());
    let own: String = own
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_control())
        .take(40)
        .collect();
    let known = own.to_ascii_lowercase();
    for (part, name) in [
        ("claude", "Claude Code"),
        ("codex", "Codex"),
        ("opencode", "OpenCode"),
        ("gemini", "Gemini CLI"),
        ("cursor", "Cursor"),
    ] {
        if known.contains(part) && !own.contains(' ') {
            return name.to_owned();
        }
    }
    own
}

fn content(answer: Answer) -> Vec<Value> {
    let mut parts = vec![json!({"type": "text", "text": answer.value.to_string()})];
    parts.extend(
        answer
            .pictures
            .into_iter()
            .map(|p| json!({"type": "image", "data": p.data, "mimeType": p.kind})),
    );
    parts
}

fn reply(id: &Value, result: Result<Value, Refusal>) -> Value {
    match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(refusal) => failure(id, refusal),
    }
}

fn failure(id: &Value, refusal: Refusal) -> Value {
    let mut error = json!({"code": refusal.code, "message": refusal.message});
    if let Some(data) = refusal.data {
        error["data"] = data;
    }
    json!({"jsonrpc": "2.0", "id": id, "error": error})
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::agent::store::AgentPaths;

    fn profile() -> PathBuf {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        std::env::temp_dir().join(format!(
            "glaze-mcp-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ))
    }

    fn talk(lines: &[Value]) -> Vec<Value> {
        let root = profile();
        let said = talk_in(&root, lines);
        let _ = std::fs::remove_dir_all(root);
        said
    }

    fn talk_in(root: &Path, lines: &[Value]) -> Vec<Value> {
        let paths = AgentPaths::for_test(root);
        std::fs::create_dir_all(&paths.config_dir).unwrap();
        let server = Server::new(Desk {
            paths,
            lock_timeout: Duration::from_secs(2),
        });
        let input: String = lines.iter().map(|l| format!("{l}\n")).collect();
        let mut output = Vec::new();
        server.run(input.as_bytes(), &mut output);
        String::from_utf8(output)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn meta() -> Value {
        json!({"io.modelcontextprotocol/protocolVersion": MODERN, "io.modelcontextprotocol/clientCapabilities": {}})
    }

    #[test]
    fn an_agent_with_a_handshake() {
        let said = talk(&[
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params":
                {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "claude-code", "version": "1"}}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": "two", "method": "tools/list"}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "resources/list"}),
        ]);
        assert_eq!(said.len(), 3, "a notification has no answer");
        assert_eq!(said[0]["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(said[0]["result"]["serverInfo"]["name"], "glaze");
        assert_eq!(said[1]["id"], "two");
        assert_eq!(
            said[1]["result"]["tools"].as_array().unwrap().len(),
            TOOLS.len()
        );
        assert!(said[1]["result"].get("resultType").is_none());
        assert_eq!(said[2]["error"]["code"], NO_METHOD);
    }

    #[test]
    fn an_agent_without_one() {
        let old = json!({"io.modelcontextprotocol/protocolVersion": "2027-01-01", "io.modelcontextprotocol/clientCapabilities": {}});
        let bare = json!({"io.modelcontextprotocol/protocolVersion": MODERN});
        let said = talk(&[
            json!({"jsonrpc": "2.0", "id": 1, "method": "server/discover", "params": {"_meta": meta()}}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {"_meta": meta()}}),
            json!({"jsonrpc": "2.0", "id": 3, "method": "tools/list", "params": {"_meta": old}}),
            json!({"jsonrpc": "2.0", "id": 4, "method": "tools/list", "params": {"_meta": bare}}),
        ]);
        assert_eq!(said[0]["result"]["supportedVersions"][0], MODERN);
        for answer in &said[..2] {
            assert_eq!(answer["result"]["resultType"], "complete");
            assert!(answer["result"]["ttlMs"].is_u64());
        }
        assert_eq!(said[2]["error"]["code"], NO_VERSION);
        assert_eq!(said[2]["error"]["data"]["supported"], json!([MODERN]));
        assert_eq!(said[3]["error"]["code"], INVALID_PARAMS);
    }

    /// An agent takes back its own change while the next one, in the same file, stays.
    #[test]
    fn an_older_change_can_be_taken_back_alone() {
        let set = |path: &str, value: Value| json!({"ops": [{"op": "set", "doc": "config", "path": path, "value": value}]});
        let call = |id: u32, name: &str, arguments: Value| {
            json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": {"name": name, "arguments": arguments, "_meta": meta()}})
        };
        let root = profile();
        let one = |message: Value| {
            let said = talk_in(&root, &[message]).remove(0);
            let text = said["result"]["content"][0]["text"].as_str().unwrap();
            serde_json::from_str::<Value>(text).unwrap()
        };
        let first = one(call(1, "config_change", set("/paused", json!(true))));
        one(call(2, "config_change", set("/pause_on_battery", json!(false))));
        let undone = one(call(3, "undo_change", json!({"id": first["undo"]})));
        assert!(undone.get("error").is_none(), "{undone}");
        let now = one(call(4, "config_read", json!({"document": "config"})));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(now["file"], json!({"pause_on_battery": false}));
    }

    #[test]
    fn a_change_can_be_taken_back_and_a_refusal_is_an_answer() {
        let call = |id: u32, name: &str, arguments: Value| {
            json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
                "params": {"name": name, "arguments": arguments, "_meta": meta()}})
        };
        let set = |path: &str, value: Value| json!({"ops": [{"op": "set", "doc": "config", "path": path, "value": value}]});
        // Calls run side by side, so each of these talks alone.
        let one = |message: Value| talk(&[message]).remove(0);

        let changed = one(call(1, "config_change", set("/paused", json!(true))));
        let text = changed["result"]["content"][0]["text"].as_str().unwrap();
        let answer: Value = serde_json::from_str(text).unwrap();
        assert_eq!(changed["result"]["isError"], false);
        assert_eq!(answer["changed"][0]["path"], "/paused");
        assert!(answer["undo"].is_string());

        for path in ["/agents/ask", "/assistant/provider", "/privacy/usage"] {
            let refused = one(call(2, "config_change", set(path, json!(false))));
            assert_eq!(refused["result"]["isError"], true, "{path}");
        }
        assert_eq!(
            one(call(3, "config_change", json!({"nope": 1})))["result"]["isError"],
            true
        );
        assert_eq!(
            one(call(4, "wait", json!({"job": "9"})))["result"]["isError"],
            true
        );
        assert_eq!(
            one(call(5, "format_disk", json!({})))["error"]["code"],
            INVALID_PARAMS
        );
    }
}
