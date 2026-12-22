//! Explicit local searches. Restart Manager accepts files, not directory handles.
use crate::sample::{Id, Sample, ticks};
use anyhow::{Result, ensure};
use std::{collections::HashSet, path::Path};
use windows::{
    Win32::{
        Foundation::*,
        NetworkManagement::IpHelper::*,
        Networking::WinSock::{AF_INET, AF_INET6},
        System::RestartManager::*,
    },
    core::{HSTRING, PCWSTR, PWSTR},
};

pub fn lookup(q: &str, s: &Sample) -> Result<HashSet<Id>> {
    if let Some(port) = q.strip_prefix(':').or_else(|| q.strip_prefix("port:")) {
        let port = port
            .trim()
            .parse::<u16>()
            .map_err(|_| anyhow::anyhow!("Enter a TCP port, such as :8080"))?;
        let mut ids = HashSet::new();
        for family in [AF_INET, AF_INET6] {
            let mut bytes = 0;
            // SAFETY: system table starts with a DWORD count and aligned DWORD-based rows.
            unsafe {
                GetExtendedTcpTable(
                    None,
                    &mut bytes,
                    false,
                    family.0.into(),
                    TCP_TABLE_OWNER_PID_LISTENER,
                    0,
                );
                ensure!(
                    (4..=16 << 20).contains(&bytes),
                    "Windows could not list listeners"
                );
                let mut buf = vec![0u32; (bytes as usize).div_ceil(4)];
                WIN32_ERROR(GetExtendedTcpTable(
                    Some(buf.as_mut_ptr().cast()),
                    &mut bytes,
                    false,
                    family.0.into(),
                    TCP_TABLE_OWNER_PID_LISTENER,
                    0,
                ))
                .ok()?;
                for i in 0..buf[0] as usize {
                    let base = buf.as_ptr().add(1);
                    let (p, pid) = if family == AF_INET {
                        let r = &*base.cast::<MIB_TCPROW_OWNER_PID>().add(i);
                        (r.dwLocalPort, r.dwOwningPid)
                    } else {
                        let r = &*base.cast::<MIB_TCP6ROW_OWNER_PID>().add(i);
                        (r.dwLocalPort, r.dwOwningPid)
                    };
                    if u16::from_be(p as u16) == port
                        && let Some(t) = s.tasks.iter().find(|t| t.id.0 == pid)
                    {
                        ids.insert(t.id);
                    }
                }
            }
        }
        return Ok(ids);
    }
    let path = Path::new(q.trim_matches('"'));
    ensure!(
        path.is_absolute() && q.as_bytes().get(1) == Some(&b':'),
        "Enter a local path"
    );
    let mut paths = vec![];
    if path.is_dir() {
        for (i, entry) in std::fs::read_dir(path)?.enumerate() {
            ensure!(i < 512, "Choose a folder with up to 512 entries");
            let f = entry?;
            if f.file_type()?.is_file() {
                paths.push(HSTRING::from(f.path().as_path()));
            }
        }
    } else {
        ensure!(path.is_file(), "Check the file path and try again");
        paths.push(HSTRING::from(path));
    }
    if paths.is_empty() {
        return Ok(HashSet::new());
    }
    let refs = paths.iter().map(|v| PCWSTR(v.as_ptr())).collect::<Vec<_>>();
    let mut key = [0; 33];
    let mut session = 0;
    // SAFETY: paths and records outlive the queries. We never request shutdown or restart.
    unsafe {
        RmStartSession(&mut session, None, PWSTR(key.as_mut_ptr())).ok()?;
        let result = (|| -> Result<_> {
            RmRegisterResources(session, Some(&refs), None, None).ok()?;
            let mut entries = vec![RM_PROCESS_INFO::default(); 32];
            loop {
                let mut n = entries.len() as u32;
                let mut needed = 0;
                let status = RmGetList(
                    session,
                    &mut needed,
                    &mut n,
                    Some(entries.as_mut_ptr()),
                    &mut 0,
                );
                if status == ERROR_MORE_DATA && needed > n && needed <= 16384 {
                    entries.resize(needed as usize, Default::default());
                    continue;
                }
                status.ok()?;
                return Ok(entries[..n as usize]
                    .iter()
                    .map(|r| Id(r.Process.dwProcessId, ticks(r.Process.ProcessStartTime)))
                    .collect());
            }
        })();
        let _ = RmEndSession(session);
        result
    }
}
#[test]
fn finds_our_listener() -> Result<()> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    let id = Id(std::process::id(), 1);
    let s = Sample {
        tasks: vec![crate::sample::Task {
            id,
            ..Default::default()
        }],
        ..Default::default()
    };
    assert!(lookup(&format!(":{}", listener.local_addr()?.port()), &s)?.contains(&id));
    Ok(())
}

#[test]
fn restart_manager_identifies_only_our_temporary_file() -> Result<()> {
    let folder = std::env::temp_dir().join(format!("tasks-lookup-{}", std::process::id()));
    std::fs::create_dir(&folder)?;
    let file = folder.join("mock.txt");
    let handle = std::fs::File::create_new(&file)?;
    let ids = lookup(&folder.display().to_string(), &Sample::default())?;
    drop(handle);
    std::fs::remove_file(&file)?;
    std::fs::remove_dir(&folder)?;
    assert!(ids.iter().any(|id| id.0 == std::process::id() && id.1 != 0));
    Ok(())
}
