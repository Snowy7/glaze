use super::*;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    process::Command,
};

#[test]
fn scrubber_and_plugin_ids_are_closed() {
    let text = Scrubbed::new(
        r#"device lost C:\Users\Alice\Desktop\offer.txt \\storage\private /home/alice secret@example.com https://secret.example/x abcDEF42_0 "glass" 'shell' `widget`"#,
    );
    let clean = serde_json::to_string(&text).unwrap();
    assert!(clean.contains("device lost"));
    for secret in [
        "Alice", "storage", "private", "offer", "alice", "secret", "abcDEF42", "glass", "shell", "widget",
    ] {
        assert!(!clean.contains(secret));
    }
    assert_eq!(Plugin::from_id("private-plugin"), Plugin::ThirdParty);
    assert_eq!(Plugin::from_id("hello-ts"), Plugin::HelloTs);
    assert!(
        serde_json::to_string(&Source::new(r"D:\Users\alice\glaze\crates\shell\src\main.rs", 9))
            .unwrap()
            .contains("crates/shell/src/main.rs")
    );
    for (place, fits) in [
        ("glaze_apps+0x12ab34", true), ("ntdll+0xa0", true), ("driver", true), ("other", true),
        ("secret", false), ("C:\\Users\\alice+0x1", false), ("ntdll+0xalice", false), ("+0x1", false),
    ] {
        assert_eq!(Frame::try_from(place.to_owned()).is_ok(), fits, "{place}");
    }
    assert_eq!(Process::of_program("glaze-native-host"), Some(Process::NativeHost));
    assert_eq!((Process::of_program("glaze-styler"), Process::of_program("glaze-nothing")), (Some(Process::AppStyler), None));
}

#[test]
fn docs_match_event_schema() {
    let doc = include_str!("../../../docs/privacy.md");
    assert_eq!(
        doc.lines().filter(|line| line.starts_with("| ")).count(),
        events::SCHEMA.len() + 2
    );
    for (event, fields) in events::SCHEMA {
        assert!(
            doc.contains(&format!("| {event} | {} |", fields.join(", "))),
            "stale entry for {event}"
        );
    }
    let display = Display {
        width: 1920,
        height: 1080,
        scale_percent: 100,
        refresh_millihz: Some(60000),
        x: -1920,
        y: 0,
        orientation: Orientation::Landscape,
        hdr: None,
    };
    for nested in [
        serde_json::json!(display),
        serde_json::json!(Source::new(file!(), line!())),
    ] {
        for key in nested.as_object().unwrap().keys() {
            assert!(doc.contains(&format!("`{key}`")), "undocumented field {key}");
        }
    }
}

fn child(name: &str) -> (std::path::PathBuf, std::process::Output) {
    let profile = std::env::temp_dir().join(format!(
        "glaze-reports-{}-{}-{name}",
        std::process::id(),
        SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir(&profile).unwrap();
    let output = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "tests::isolated", "--nocapture"])
        .env("APPDATA", &profile)
        .env("LOCALAPPDATA", &profile)
        .env("GLAZE_TEST_REPORTS", name)
        .output()
        .unwrap();
    (profile, output)
}

#[test]
fn panic_is_persisted_before_child_exits() {
    let (path, output) = child("panic");
    assert!(!output.status.success());
    let raw = std::fs::read_to_string(path.join("glaze/telemetry/reports.json")).unwrap();
    assert!(raw.contains("\"event\":\"panic\"") && raw.contains("crates/telemetry/src/tests.rs"));
    assert!(!raw.contains("alice") && !raw.contains("supersecret"));
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn real_winhttp_batch_consent_bounds_and_deletion() {
    let (path, output) = child("batch");
    assert!(
        output.status.success(),
        "{} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::remove_dir_all(path).unwrap();
}

#[test]
fn isolated() {
    let Ok(mode) = std::env::var("GLAZE_TEST_REPORTS") else {
        return;
    };
    let profile = std::path::PathBuf::from(std::env::var_os("APPDATA").unwrap());
    assert_eq!(profile.as_os_str(), std::env::var_os("LOCALAPPDATA").unwrap());
    assert!(
        profile
            .file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("glaze-reports-")
    );
    let mut config = Config::default();
    let yes = PrivacyConfig {
        usage: Some(true),
        errors: Some(true),
    };
    if mode == "panic" {
        config.privacy = yes;
        config.save().unwrap();
        panic_hook(Process::Shell);
        panic!(r#"device lost C:\Users\alice\file.txt supersecret"#);
    }
    let usage = Event::AppOpened { app: App::Studio };
    let error = Event::DeviceLost { hresult: -7 };
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let host = format!("http://{}", listener.local_addr().unwrap());
    for choice in [None, Some(false)] {
        config.privacy = PrivacyConfig {
            usage: choice,
            errors: choice,
        };
        config.save().unwrap();
        spool::append(usage.clone()).unwrap();
        spool::append(error.clone()).unwrap();
        transport::send(&host, "dummy").unwrap();
        assert!(!spool::dir().unwrap().exists());
        assert_eq!(
            listener.accept().unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock
        );
    }
    config.privacy = yes;
    config.save().unwrap();
    if !available() {
        init(Process::Studio);
        report(usage.clone());
        assert!(!prompt_due(PrivacyConfig::default()));
        assert!(!spool::dir().unwrap().exists());
    }
    spool::append(usage.clone()).unwrap();
    spool::append(error.clone()).unwrap();
    config.privacy.usage = Some(false);
    config.save().unwrap();
    let before = spool::snapshot().unwrap();
    assert_eq!(before.queued().count(), 1);
    listener.set_nonblocking(false).unwrap();
    let server = std::thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut reader = BufReader::new(&mut socket);
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(line.starts_with("POST /batch/ "));
        let mut len = 0;
        loop {
            line.clear();
            assert!(reader.read_line(&mut line).unwrap() > 0);
            if line == "\r\n" {
                break;
            }
            if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                len = value.trim().parse().unwrap();
            }
        }
        let mut buf = vec![0; len];
        reader.read_exact(&mut buf).unwrap();
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .unwrap();
        serde_json::from_slice::<serde_json::Value>(&buf).unwrap()
    });
    transport::send(&host, "dummy").unwrap();
    let body = server.join().unwrap();
    assert_eq!(body["api_key"], "dummy");
    assert_eq!(body["batch"].as_array().unwrap().len(), 1);
    let item = &body["batch"][0];
    assert_eq!(item["event"], "device_lost");
    assert_eq!(item["properties"]["hresult"], -7);
    assert_eq!(item["properties"]["distinct_id"], before.install_id());
    assert_eq!(item["properties"]["$geoip_disable"], true);
    assert_eq!(item["properties"]["$process_person_profile"], false);
    for key in item["properties"]
        .as_object()
        .unwrap()
        .keys()
        .filter(|k| *k != "hresult")
    {
        assert!(include_str!("../../../docs/privacy.md").contains(&format!("`{key}`")));
    }
    assert_eq!(spool::snapshot().unwrap().queued().count(), 0);
    config.privacy = yes;
    config.save().unwrap();
    spool::append(usage).unwrap();
    for day in [1, 1, 2] {
        spool::daily(day, |_| Event::Heartbeat {
            features: vec![Feature::Widgets],
            widget_count: 1,
            plugin_count: 0,
        })
        .unwrap();
    }
    let daily = spool::snapshot().unwrap();
    assert_eq!(
        daily
            .queued()
            .filter(|r| matches!(r.event, Event::Install { .. }))
            .count(),
        1
    );
    assert_eq!(
        daily
            .queued()
            .filter(|r| matches!(r.event, Event::Heartbeat { .. }))
            .count(),
        2
    );
    let large = Event::Heartbeat {
        features: vec![Feature::Wallpaper; 3500],
        widget_count: 3,
        plugin_count: 0,
    };
    for _ in 0..10 {
        spool::append(large.clone()).unwrap();
    }
    let state = spool::snapshot().unwrap();
    assert!(state.records.front().unwrap().seq > 3);
    let file = spool::dir().unwrap().join(spool::FILE);
    assert!(file.metadata().unwrap().len() <= 256 * 1024);
    forget().unwrap();
    assert!(!file.exists());
    spool::append(error).unwrap();
    assert_ne!(spool::snapshot().unwrap().id, before.id);
    config.privacy = PrivacyConfig {
        usage: Some(false),
        errors: Some(false),
    };
    config.save().unwrap();
    assert!(spool::snapshot().unwrap().records.is_empty());
    assert!(!file.exists());
}
