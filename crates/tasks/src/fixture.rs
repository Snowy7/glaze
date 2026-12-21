//! Entirely invented data; fixture actions never reach Windows.
use crate::{sample::*, services::Service, startup::Startup};

pub fn sample(frame: usize) -> Sample {
    let wave = |seed: usize| {
        let t = (frame + seed * 13) as f64;
        (t * 0.3).sin() * 0.28 + (t * 0.87).cos() * 0.17 + (t * 0.13).cos() * 0.28 + 0.85
    };
    let mut s = Sample {
        cpu: Some(24. * wave(1)),
        physical: 32 << 30,
        free: (15. * wave(0).powf(0.15) * 1073741824.) as u64,
        committed: 22 << 30,
        limit: 48 << 30,
        cached: 7 << 30,
        uptime: 134422,
        speed: 4270.,
        cores: (0..16).map(|i| wave(i) * (12. + i as f64)).collect(),
        devices: vec![
            Device {
                kind: Kind::Disk,
                name: "Disk 0  C:".into(),
                model: "SSD".into(),
                value: wave(2) * 8e6,
                read: wave(2) * 6e6,
                write: wave(2) * 2e6,
            },
            Device {
                kind: Kind::Disk,
                name: "Disk 1  D:".into(),
                model: "HDD".into(),
                value: wave(3) * 2e5,
                read: wave(3) * 2e5,
                write: 0.,
            },
            Device {
                kind: Kind::Network,
                name: "Wi-Fi".into(),
                model: "Network adapter".into(),
                value: wave(4) * 3e6,
                read: wave(4) * 2e6,
                write: wave(4) * 1e6,
            },
            Device {
                kind: Kind::Gpu,
                name: "GPU 0".into(),
                model: "Busiest engine".into(),
                value: wave(5) * 34.,
                read: 0.,
                write: 0.,
            },
        ],
        ..Default::default()
    };
    for (i, (name, n, mb, cpu)) in [
        ("Orbit Browser", 9, 2180, 7.4),
        ("Canvas", 3, 1130, 3.8),
        ("Notes", 1, 107, 0.2),
        ("Studio", 4, 710, 4.2),
        ("Music", 2, 372, 1.3),
        ("Terminal", 1, 96, 0.1),
        ("Atlas Research Library and Document Workspace", 2, 274, 0.4),
        ("glaze-tasks", 1, 37, 0.1),
        ("glaze-wallpaper", 1, 108, 0.2),
        ("glaze-shell", 1, 49, 0.1),
        ("File indexer", 1, 152, 0.7),
        ("Audio service", 1, 19, 0.3),
        ("Local storage", 1, 47, 0.1),
    ]
    .into_iter()
    .enumerate()
    {
        for j in 0..n {
            let pid = 1024 + s.tasks.len() as u32 * 4;
            let path = format!(r"C:\Apps\{name}\{name}.exe");
            let glaze = name.starts_with("glaze-");
            s.tasks.push(Task {
                id: Id(pid, 133631424000000000),
                window: (i < 8 && j == 0).then(|| (1, name.into())),
                info: Info {
                    name: format!("{name}.exe"),
                    user: if i < 10 { "Alex" } else { "System" }.into(),
                    command: format!("\"{path}\" --profile default"),
                    path,
                    glaze,
                    session: 1,
                    protected: glaze || i >= 10,
                }
                .into(),
                threads: 12 + i as u32,
                handles: 172 + i as u32 * 24,
                usage: Usage {
                    memory: (mb << 20) / n,
                    cpu: Some(cpu / n as f64),
                    io: Some(if j == 0 { cpu * 108432. } else { 0. }),
                    gpu: Some(if i % 3 == 0 { cpu / n as f64 * 1.5 } else { 0. }),
                },
                private: (mb << 19) / n,
                ..Default::default()
            });
        }
    }
    for i in 0..120 {
        s.tasks.push(Task {
            id: Id(3000 + i, 133631424000000000),
            info: Info {
                name: format!("Background worker {}", i + 1),
                user: "System".into(),
                protected: true,
                ..Default::default()
            }
            .into(),
            usage: Usage {
                cpu: Some(0.),
                memory: (1 + (i % 12) as u64) << 20,
                io: Some(0.),
                gpu: Some(0.),
            },
            threads: 3,
            handles: 42,
            ..Default::default()
        });
    }
    s
}

pub fn services() -> Vec<Service> {
    [
        "Audio",
        "Print spooler",
        "Device association",
        "Search",
        "Time synchronization",
        "Background transfer",
        "Storage",
        "Diagnostics",
    ]
    .iter()
    .enumerate()
    .map(|(i, n)| Service {
        name: n.replace(' ', ""),
        title: n.to_string(),
        user: "Local system".into(),
        mode: if i % 2 == 1 { "Manual" } else { "Automatic" },
        state: if i % 3 == 1 { "Stopped" } else { "Running" },
        pid: if i % 3 == 1 { 0 } else { 1116 },
        as_of: u64::MAX,
    })
    .collect()
}
pub fn startup() -> Vec<Startup> {
    [
        "Orbit Browser",
        "Canvas",
        "Studio",
        "Music",
        "Terminal",
        "Atlas Research Library and Document Workspace",
    ]
    .iter()
    .enumerate()
    .map(|(i, n)| Startup {
        name: n.to_string(),
        publisher: format!("{} Software", n.split_whitespace().next().unwrap()),
        location: format!(r"C:\Apps\{n}.exe"),
        common: i % 3 == 0,
        source: if i == 1 { "StartupFolder" } else { "Run" },
        enabled: Some(i % 2 == 0),
    })
    .collect()
}
