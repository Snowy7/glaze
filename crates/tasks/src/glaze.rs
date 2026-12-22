use crate::{sample::Sample, services::Service};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    io::Write,
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};

#[derive(Default, Clone, Copy)]
pub struct Reading {
    pub pc: f64,
    pub cpu: f64,
    pub private: u64,
    pub resident: u64,
    pub hosts: usize,
    pub service: f64,
}
impl Reading {
    pub fn from(s: &Sample, services: &[Service]) -> Self {
        let mut v = Self {
            pc: s.cpu.unwrap_or_default(),
            ..Default::default()
        };
        for p in &s.tasks {
            if p.info.glaze {
                v.cpu += p.usage.cpu.unwrap_or_default();
                v.private += p.private;
                v.resident += p.usage.memory;
            }
            if let Some(cpu) = p.usage.cpu
                && services.iter().any(|svc| svc.hosts(p.id))
            {
                v.hosts += 1;
                v.service += cpu;
            }
        }
        v
    }
}

pub struct Measurement {
    pub roster: Vec<Service>,
    pub readings: Vec<Reading>,
    pub start: std::time::Instant,
}
impl Measurement {
    pub fn push(&mut self, s: &Sample) -> Option<Reading> {
        s.cpu?;
        self.readings.push(Reading::from(s, &self.roster));
        if self.start.elapsed().as_secs_f64() < 10. {
            return None;
        }
        let mut result = *self.readings.last()?;
        let mean = |f: fn(&Reading) -> f64| {
            self.readings.iter().map(f).sum::<f64>() / self.readings.len() as f64
        };
        result.pc = mean(|s| s.pc);
        result.cpu = mean(|s| s.cpu);
        result.service = mean(|s| s.service);
        Some(result)
    }
}

pub struct Edit {
    pub undo: Option<String>,
    token: String,
}
impl Edit {
    pub fn review(undo: Option<String>) -> Result<Self> {
        let mut edit = Self {
            undo,
            token: String::new(),
        };
        let plan = edit.control()?;
        ensure!(plan["noop"] != true, "Already set");
        ensure!(
            edit.undo.is_none() || plan["matches_recorded_after"] == true,
            "Settings have changed. Undo cancelled."
        );
        edit.token = plan["expected_state"]
            .as_str()
            .context("Missing settings preview")?
            .into();
        ensure!(!edit.token.is_empty(), "Missing state token");
        Ok(edit)
    }
    pub fn apply(&self) -> Result<Option<String>> {
        let result = self.control()?;
        if self.undo.is_some() {
            Ok(None)
        } else {
            Ok(Some(
                result["history_id"]
                    .as_str()
                    .context("Saved, but undo is unavailable")?
                    .into(),
            ))
        }
    }
    fn control(&self) -> Result<Value> {
        let mut cmd = Command::new(std::env::current_exe()?.with_file_name("glaze-ctl.exe"));
        cmd.creation_flags(0x08000000)
            .arg("--compact")
            .stdout(Stdio::piped())
            .stdin(Stdio::piped());
        if let Some(id) = &self.undo {
            cmd.args(["undo", "--id", id]);
        } else {
            cmd.args(["patch", "--stdin"]);
        }
        if !self.token.is_empty() {
            cmd.args(["--apply", "--expected-state", &self.token]);
        }
        let mut child = cmd.spawn().context("Could not open glaze-ctl")?;
        if self.undo.is_none() {
            let ops = [
                ("/engine/fps", json!(24)),
                ("/pause_on_battery", json!(true)),
                ("/pause_on_fullscreen", json!(true)),
                ("/engine/during_games", json!("pause")),
                ("/system/power_mode", json!("efficiency")),
            ]
            .map(|(path, value)| json!({"doc":"config","op":"set","path":path,"value":value}));
            let payload = json!({"summary":"Glaze efficiency mode","ops":ops});
            child
                .stdin
                .take()
                .context("Settings input unavailable")?
                .write_all(payload.to_string().as_bytes())?;
        }
        let out = child.wait_with_output()?;
        let response: Value = serde_json::from_slice(&out.stdout)?;
        ensure!(
            out.status.success() && response["ok"] == true,
            "{}",
            response
                .pointer("/error/message")
                .and_then(Value::as_str)
                .unwrap_or("Refresh settings and try again")
        );
        Ok(response)
    }
}

#[test]
fn shared_hosts_count_once_and_reused_pids_never_count() {
    use crate::sample::*;
    let mut sample = Sample::default();
    sample.tasks.push(Task {
        id: Id(12, 100),
        usage: Usage {
            cpu: Some(4.),
            ..Default::default()
        },
        ..Default::default()
    });
    let service = Service {
        name: String::new(),
        title: String::new(),
        state: "Running",
        mode: "",
        dependencies: String::new(),
        user: String::new(),
        pid: 12,
        as_of: 100,
    };
    let roster = [service.clone(), service];
    assert_eq!(Reading::from(&sample, &roster).service, 4.);
    sample.tasks[0].id.1 += 1;
    assert_eq!(Reading::from(&sample, &roster).hosts, 0);
}
