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
        standby: Some(6 << 30),
        modified: Some(512 << 20),
        cached: 7 << 30,
        uptime: 134422,
        speed: 4270.,
        cores: (0..16).map(|i| wave(i) * (12. + i as f64)).collect(),
        devices: vec![
            Device {
                facts: vec![
                    ("Active".into(), "31%".into()),
                    ("Response".into(), "0.6 ms".into()),
                ],
                volumes: vec![(r"C:\".into(), 145 << 30)],
                kind: Kind::Disk,
                name: "Disk 0  C:".into(),
                model: "SSD".into(),
                value: wave(2) * 8e6,
                read: wave(2) * 6e6,
                write: wave(2) * 2e6,
            },
            Device {
                facts: vec![
                    ("Active".into(), "4%".into()),
                    ("Response".into(), "2.8 ms".into()),
                ],
                volumes: vec![(r"D:\".into(), 310 << 30)],
                kind: Kind::Disk,
                name: "Disk 1  D:".into(),
                model: "HDD".into(),
                value: wave(3) * 2e5,
                read: wave(3) * 2e5,
                write: 0.,
            },
            Device {
                facts: vec![],
                volumes: vec![],
                kind: Kind::Network,
                name: "Wi-Fi".into(),
                model: "Network adapter".into(),
                value: wave(4) * 3e6,
                read: wave(4) * 2e6,
                write: wave(4) * 1e6,
            },
            Device {
                facts: [
                    ("3D", "18.4%"),
                    ("Copy", "5%"),
                    ("Dedicated", "3.4 GB"),
                    ("Shared", "214 MB"),
                    ("Temperature", "51 °C"),
                    ("Clock", "1840 MHz"),
                    ("Fan", "950 rpm"),
                ]
                .map(|(a, b)| (a.into(), b.into()))
                .into(),
                volumes: vec![],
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
                id: Id(pid, 133631424000000000 + j),
                parent: if j > 0 { pid - j as u32 * 4 } else { 0 },
                hung: i == 1 && j == 0,
                window: (i < 8 && j == 0).then(|| (1, name.into())),
                info: Info {
                    name: format!("{name}.exe"),
                    user: if i < 10 { "Alex" } else { "System" }.into(),
                    command: format!("\"{path}\" --profile default"),
                    path,
                    windows: i >= 10,
                    glaze,
                    session: 1,
                    protected: glaze || i >= 10,
                }
                .into(),
                threads: 12 + i as u32,
                handles: 172 + i as u32 * 24,
                usage: Usage {
                    memory: if j == 0 {
                        (mb << 19) + (mb << 19) / n
                    } else {
                        (mb << 19) / n
                    },
                    cpu: Some(if j == 0 {
                        cpu * 0.7 + cpu * 0.3 / n as f64
                    } else {
                        cpu * 0.3 / n as f64
                    }),
                    io: Some(if j == 0 { cpu * 108432. } else { 0. }),
                    gpu: Some(if i % 3 == 0 { cpu / n as f64 * 1.5 } else { 0. }),
                },
                private: (mb << 19) / n,
                ..Default::default()
            });
        }
    }

    if (34..59).contains(&frame) {
        let burst = if frame == 58 { 54. } else { wave(2) * 7. };
        s.cpu = Some((s.cpu.unwrap() + burst).min(100.));
        s.tasks.push(Task {
            id: Id(1996, 133631424000000040),
            info: Info {
                name: "Video export.exe".into(),
                ..Default::default()
            }
            .into(),
            usage: Usage {
                cpu: Some(burst),
                memory: 760 << 20,
                ..Default::default()
            },
            ..Default::default()
        });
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
        dependencies: "Remote procedure call".into(),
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
        added: "2026-10-11".into(),
        image: Some(format!(r"C:\Apps\{n}\{n}.exe")),
        publisher: format!("{} Software", n.split_whitespace().next().unwrap()),
        location: format!(r"C:\Apps\{n}.exe"),
        common: i % 3 == 0,
        source: if i == 2 {
            "Scheduled task"
        } else if i == 1 {
            "StartupFolder"
        } else {
            "Run"
        },
        enabled: Some(i % 2 == 0),
    })
    .collect()
}
