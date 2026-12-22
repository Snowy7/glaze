//! The preview never dispatches a change or opens a native dialog.
use crate::{
    devices::{Device, problem},
    disks::{Disk, Volume},
    events::Event,
    registry::{Key, Value},
};
pub fn key(path: &str) -> Key {
    let keys = match path.rsplit('\\').next().unwrap_or_default() {
        "HKEY_CURRENT_USER" => vec![
            "AppEvents",
            "Console",
            "Control Panel",
            "Environment",
            "Keyboard Layout",
            "Network",
            "Software",
            "System",
        ],
        "Software" => vec!["Classes", "Glaze", "Microsoft", "Policies", "Windows"],
        "Glaze" => vec![
            "Appearance",
            "Desktop",
            "Displays",
            "Keyboard",
            "Media",
            "Search",
            "Themes",
            "Windows",
        ],
        _ => vec![],
    };
    let values = if path.ends_with("Glaze") {
        [
            ("Accent", 1, "Sea glass"),
            ("AutoHide", 4, "0"),
            ("CacheLimit", 11, "536870912"),
            ("InstallPath", 2, r"%LOCALAPPDATA%\Glaze"),
            ("LastDisplay", 1, "Studio display"),
            ("PanelOrder", 7, "Desktop\nFiles\nMusic"),
            ("Preview", 3, "10 2a ff 00 45 60"),
            ("Scale", 4, "150"),
            ("ShowClock", 4, "1"),
            ("Theme", 1, "Follow Windows"),
        ]
        .into_iter()
        .filter_map(|(n, t, s)| Value::parse(n.into(), t, s).ok())
        .collect()
    } else {
        vec![]
    };
    Key {
        keys: keys.into_iter().map(String::from).collect(),
        values,
        admin: path.contains("LOCAL_MACHINE"),
    }
}
pub fn events() -> Vec<Event> {
    [
 ("Kernel-Power",41,1,"16:42:08",1,"The system has rebooted without cleanly shutting down first. This error could be caused if the system stopped responding, crashed, or lost power unexpectedly."),
 ("DNS Client Events",1014,3,"15:25:01",12,"Name resolution timed out after none of the configured DNS servers responded."),
 ("Application Error",1000,2,"14:16:50",3,"Canvas stopped responding and was closed. Check for an update from the publisher."),
 ("Service Control Manager",7009,2,"13:01:26",2,"A timeout was reached while waiting for the print service to connect."),
 ("Display",4101,3,"11:52:34",1,"The display driver stopped responding and has recovered."),
 ("Windows Update Client",20,2,"10:36:05",1,"Windows could not install the latest update. Check the network connection and try again."),
 ("Time Service",134,3,"09:21:15",5,"Time synchronization was interrupted because the server was unavailable."),
 ("Disk",153,3,"08:12:44",1,"Windows retried a read operation on disk 2."),
 ("BugCheck",1001,2,"07:15:08",1,"The computer has rebooted from a bugcheck. The bugcheck was 0x0000007E.")
 ].into_iter().map(|(s,id,level,t,count,message)|Event{source:s.into(),id,log:if id==1000{"Application".into()}else{"System".into()},level,time:format!("Tuesday, 22 December 2026  {t}"),message:message.into(),count,ticks:0}).collect()
}
pub fn devices(hidden: bool) -> Vec<Device> {
    [
        ("USB", "USB audio interface", "North Sound", 28),
        ("Bluetooth", "Bluetooth adapter", "Intel", 22),
        ("Audio", "Studio headphones", "North Sound", 0),
        ("Camera", "HD webcam", "Vision", 0),
        ("Display", "Integrated graphics", "Intel", 0),
        ("Keyboard", "Wireless keyboard", "Contour", 0),
        ("Monitor", "Studio display", "Vision", 0),
        ("Net", "Wi-Fi 6E adapter", "Intel", 0),
        ("Processor", "Desktop processor", "AMD", 0),
        ("USB", "Portable drive", "Orbit", 45),
    ]
    .into_iter()
    .filter(|(_, _, _, c)| hidden || *c != 45)
    .enumerate()
    .map(|(i, (kind, name, maker, code))| Device {
        id: format!(r"USB\VID_2109&PID_081{i}\00000012"),
        name: name.into(),
        maker: maker.into(),
        kind: kind.into(),
        driver: if code == 28 {
            "".into()
        } else {
            "10.2.0.53".into()
        },
        date: if code == 28 {
            "".into()
        } else {
            "2026-07-01".into()
        },
        hardware: format!("USB\\VID_2109&PID_081{i}&REV_0100\nUSB\\VID_2109&PID_081{i}"),
        location: format!("Port {} · USB hub 1", i + 1),
        code,
        advice: problem(code),
    })
    .collect()
}
pub fn disks() -> Vec<Disk> {
    [
        (
            0,
            "Studio SSD",
            "NVMe",
            1024,
            vec![
                ("Windows", "C", "NTFS", 512, 142, true),
                ("Projects", "D", "NTFS", 384, 218, false),
                ("Recovery", "", "NTFS", 1, 0, true),
            ],
        ),
        (
            1,
            "Portable SSD",
            "USB",
            512,
            vec![
                ("Archive", "E", "exFAT", 320, 86, false),
                ("Photos", "F", "NTFS", 192, 126, false),
            ],
        ),
        (
            2,
            "Camera card",
            "SD",
            64,
            vec![("Camera", "G", "exFAT", 64, 32, false)],
        ),
    ]
    .into_iter()
    .map(|(number, name, bus, gb, parts)| {
        let mut offset = 1 << 20;
        let volumes = parts
            .into_iter()
            .enumerate()
            .map(|(i, (name, letter, fs, cap, free, protected))| {
                let size = cap << 30;
                let v = Volume {
                    part: i as u32 + 1,
                    id: format!("volume-{number}-{i}"),
                    name: name.into(),
                    letter: letter.into(),
                    fs: fs.into(),
                    health: "Healthy".into(),
                    kind: "Basic".into(),
                    size,
                    capacity: size,
                    free: free << 30,
                    offset,
                    protected,
                };
                offset += size;
                v
            })
            .collect();
        Disk {
            number,
            id: format!("disk-{number}"),
            name: name.into(),
            style: "GPT".into(),
            bus: bus.into(),
            size: (gb << 30) + (2 << 20),
            health: "Healthy".into(),
            system: number == 0,
            volumes,
            ..Default::default()
        }
    })
    .collect()
}

pub fn system(page: crate::app::Page) -> Vec<crate::system::Entry> {
    use crate::{
        app::Page,
        system::{Entry, Folder, Timing},
    };
    let row = |name: &str, summary: &str, detail: &str, enabled| Entry {
        id: name.into(),
        name: name.into(),
        summary: summary.into(),
        detail: detail.into(),
        enabled,
        ..Default::default()
    };
    match page {
        Page::Variables => vec![
            Entry {
                id: "You/Path".into(),
                folders: [
                    (r"C:\Windows\System32", ""),
                    (r"C:\Tools\bin", ""),
                    (r"C:\Old SDK", "Missing"),
                    (r"C:\Tools\bin", "Repeated"),
                ]
                .map(|(path, issue)| Folder {
                    path: path.into(),
                    issue: issue.into(),
                })
                .to_vec(),
                ..row(
                    "Path",
                    "You",
                    r"C:\Windows\System32;C:\Tools\bin;C:\Old SDK;C:\Tools\bin",
                    None,
                )
            },
            row("Path", "PC", r"%SystemRoot%\System32", None),
            row("TEMP", "You", r"%USERPROFILE%\AppData\Local\Temp", None),
            row("OS", "PC", "Windows_NT", None),
        ],
        Page::Hosts => crate::system::hosts(
            "127.0.0.1 localhost\n192.0.2.4 studio.local\n# 192.0.2.5 test.local\n300.2.1.5 printer.local\n",
        ),
        Page::Scheduled => vec![
            row(
                "Back up photos",
                "Ready  ·  Daily",
                "Photos.exe /backup\nLast run yesterday at 8:00 PM  ·  Finished successfully\nNext run today at 8:00 PM",
                Some(true),
            ),
            Entry {
                kind: 4,
                ..row(
                    "Sync calendar",
                    "Running  ·  At sign-in",
                    "Calendar.exe",
                    Some(true),
                )
            },
            row(
                "Archive downloads",
                "Off  ·  Weekly",
                "Archive.exe",
                Some(false),
            ),
        ],
        Page::Connections => vec![
            Entry {
                original: "192.0.2.40".into(),
                ..row(
                    "Browser",
                    "TCP 51240  →  192.0.2.40  port 443",
                    "Connected  ·  Process 5284\nThis PC  192.0.2.1  port 51240",
                    None,
                )
            },
            row(
                "Music",
                "TCP 8090  ·  Listening",
                "Process 4216\nThis PC  127.0.0.1  port 8090",
                None,
            ),
            row("Messages", "UDP 5353  ·  Listening", "Process 1380", None),
        ],
        Page::Startup => vec![
            row(
                "Cloud sync",
                "Added 4.3 seconds at start-up",
                "Cloud.exe",
                Some(true),
            ),
            Entry {
                timings: [
                    ("Today at 8:04 AM", 18.2),
                    ("Yesterday at 9:10 AM", 14.8),
                    ("Monday at 8:30 AM", 16.9),
                ]
                .map(|(date, seconds)| Timing {
                    date: date.into(),
                    seconds,
                })
                .to_vec(),
                ..row(
                    "Recent starts",
                    "18.2 seconds",
                    "Windows includes background work in its start-up time.",
                    None,
                )
            },
            row("Messages", "No delay reported", "Messages.exe", Some(true)),
        ],
        Page::Fonts => [
            "Georgia",
            "Segoe UI",
            "Consolas",
            "Arial",
            "Cambria",
            "Verdana",
            "Times New Roman",
        ]
        .map(|s| row(s, "Installed", "Managed by Windows.", None))
        .to_vec(),
        _ => vec![],
    }
}
