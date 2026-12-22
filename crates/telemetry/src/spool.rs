//! A single atomic snapshot shared by all processes. Never hold the lock during HTTP.
use crate::Event;
use anyhow::{Context, Result, ensure};
use glaze_config::{Config, PrivacyConfig};
use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, fs, path::PathBuf};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::CoCreateGuid, Threading::*},
    },
    core::{PCWSTR, w},
};

const LIMIT: usize = 256 * 1024;
pub(crate) const FILE: &str = "reports.json";

pub(crate) fn dir() -> Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("no local profile")?)
            .join("glaze")
            .join("telemetry"),
    )
}

struct Lock(HANDLE);
impl Lock {
    fn take() -> Result<Self> {
        // SAFETY: fixed name and no borrowed handles. A dead writer leaves the previous snapshot intact.
        unsafe {
            let handle = CreateMutexW(None, false, w!("Local\\glaze.telemetry"))?;
            match WaitForSingleObject(handle, 1500) {
                WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Self(handle)),
                _ => {
                    let _ = CloseHandle(handle);
                    anyhow::bail!("reports busy")
                }
            }
        }
    }
}
impl Drop for Lock {
    fn drop(&mut self) {
        // SAFETY: this thread owns the mutex, released exactly once.
        unsafe {
            let _ = ReleaseMutex(self.0);
            let _ = CloseHandle(self.0);
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub(crate) struct Record {
    pub seq: u64,
    pub sent: bool,
    pub version: [u32; 3],
    pub windows_build: u32,
    /// When the program was linked: which symbols belong to its places in the code.
    #[serde(default)]
    pub build: u32,
    pub event: Event,
}

#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Spool {
    pub id: [u8; 16],
    seq: u64,
    version: Option<[u32; 3]>,
    day: Option<u64>,
    /// Up to when Windows' own log was read.
    #[serde(default)]
    looked: Option<u64>,
    #[serde(deserialize_with = "known")]
    pub records: VecDeque<Record>,
}

/// Leaves out what another version of Glaze wrote and this one doesn't know: one such record
/// must not stop all others.
fn known<'de, D: serde::Deserializer<'de>>(from: D) -> std::result::Result<VecDeque<Record>, D::Error> {
    let all = Vec::<serde_json::Value>::deserialize(from)?;
    Ok(all.into_iter().filter_map(|record| serde_json::from_value(record).ok()).collect())
}

/// The link time in the header of the program or library this code is in.
fn linked() -> u32 {
    use windows::Win32::System::LibraryLoader::*;
    let mut module = HMODULE::default();
    // SAFETY: the address is this function's own, so its image stays loaded; a loaded image starts
    // with the headers read here.
    unsafe {
        let flags = GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
        if GetModuleHandleExW(flags, PCWSTR(linked as fn() -> u32 as *const u16), &mut module).is_err() {
            return 0;
        }
        let base = module.0.cast::<u8>();
        let header = base.add(0x3c).cast::<u32>().read_unaligned();
        base.add(header as usize + 8).cast::<u32>().read_unaligned()
    }
}

fn version() -> [u32; 3] {
    [
        env!("CARGO_PKG_VERSION_MAJOR"),
        env!("CARGO_PKG_VERSION_MINOR"),
        env!("CARGO_PKG_VERSION_PATCH"),
    ]
    .map(|v| v.parse().unwrap_or_default())
}

fn build() -> u32 {
    use windows::Win32::System::Registry::*;
    let mut bytes = [0u16; 32];
    let mut len = size_of_val(&bytes) as u32;
    // SAFETY: read a single REG_SZ into a bounded UTF-16 buffer.
    unsafe {
        if RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion"),
            w!("CurrentBuildNumber"),
            RRF_RT_REG_SZ,
            None,
            Some(bytes.as_mut_ptr().cast()),
            Some(&mut len),
        )
        .is_err()
        {
            return 0;
        }
    }
    String::from_utf16_lossy(&bytes)
        .trim_end_matches('\0')
        .parse()
        .unwrap_or_default()
}

impl Spool {
    fn read() -> Result<Self> {
        let path = dir()?.join(FILE);
        if !path.try_exists()? {
            return Ok(Self::default());
        }
        ensure!(path.metadata()?.len() <= LIMIT as u64, "oversized spool");
        Ok(serde_json::from_slice(&fs::read(path)?)?)
    }

    fn save(&mut self) -> Result<()> {
        let dir = dir()?;
        fs::create_dir_all(&dir)?;
        let mut data = serde_json::to_vec(self)?;
        if data.len() > LIMIT {
            let mut len = data.len();
            while len > LIMIT && !self.records.is_empty() {
                let i = self.records.iter().position(|r| r.sent).unwrap_or(0);
                let dropped = self.records.remove(i).unwrap();
                len -= serde_json::to_vec(&dropped)?.len() + usize::from(!self.records.is_empty());
            }
            data = serde_json::to_vec(self)?;
        }
        ensure!(data.len() <= LIMIT, "oversized snapshot");
        let tmp = dir.join("reports.tmp");
        fs::write(&tmp, data)?;
        fs::rename(tmp, dir.join(FILE))?;
        Ok(())
    }

    fn push(&mut self, event: Event) -> Result<()> {
        if self.id == [0; 16] {
            // SAFETY: no parameters or COM initialization required.
            self.id = unsafe { CoCreateGuid()? }.to_u128().to_be_bytes();
        }
        self.seq = self.seq.checked_add(1).context("invalid sequence")?;
        self.records.push_back(Record {
            seq: self.seq,
            sent: false,
            version: version(),
            windows_build: build(),
            build: linked(),
            event,
        });
        Ok(())
    }

    fn prune(&mut self, privacy: PrivacyConfig) -> bool {
        let n = self.records.len();
        let clear = !privacy.shares_usage() && self.version.is_some();
        if clear {
            self.day = None;
            self.version = None;
        }
        self.records.retain(|r| r.event.allowed(privacy));
        clear || n != self.records.len()
    }

    pub fn queued(&self) -> impl Iterator<Item = &Record> {
        self.records.iter().filter(|r| !r.sent)
    }

    pub fn install_id(&self) -> String {
        format!("{:032x}", u128::from_be_bytes(self.id))
    }
}

pub(crate) fn append(event: Event) -> Result<()> {
    let _lock = Lock::take()?;
    let privacy = Config::load()?.privacy;
    if !event.allowed(privacy) {
        return Ok(());
    }
    let mut spool = Spool::read()?;
    spool.prune(privacy);
    spool.push(event)?;
    spool.save()
}

pub(crate) fn snapshot() -> Result<Spool> {
    let _lock = Lock::take()?;
    let privacy = Config::load()?.privacy;
    if !privacy.shares_usage() && !privacy.shares_errors() {
        delete()?;
        return Ok(Spool::default());
    }
    let mut spool = Spool::read()?;
    if spool.prune(privacy) {
        spool.save()?;
    }
    Ok(spool)
}

/// Adds what Windows wrote down about our programs since it was last read.
pub(crate) fn look() -> Result<()> {
    let _lock = Lock::take()?;
    let privacy = Config::load()?.privacy;
    if !privacy.shares_errors() {
        return Ok(());
    }
    let mut spool = Spool::read()?;
    let now = crate::seconds();
    // The first time there is nothing to catch up on: sharing starts now.
    let since = spool.looked.replace(now).map_or(0, |last| now.saturating_sub(last));
    if since > 0 {
        for event in crate::windows_log::since(std::time::Duration::from_secs(since))?.into_iter().take(20) {
            spool.push(event)?;
        }
    }
    spool.save()
}

pub(crate) fn daily(day: u64, heartbeat: impl FnOnce(&Config) -> Event) -> Result<()> {
    let _lock = Lock::take()?;
    let config = Config::load()?;
    if !config.privacy.shares_usage() {
        return Ok(());
    }
    let mut spool = Spool::read()?;
    if spool.day == Some(day) && spool.version == Some(version()) {
        return Ok(());
    }
    spool.prune(config.privacy);
    if spool.version != Some(version()) {
        spool.push(Event::Install {
            upgrade: spool.version.is_some(),
        })?;
        spool.version = Some(version());
    }
    if spool.day != Some(day) {
        spool.push(heartbeat(&config))?;
        spool.day = Some(day);
    }
    spool.save()
}

pub(crate) fn delivered(id: [u8; 16], through: u64) -> Result<()> {
    let _lock = Lock::take()?;
    let mut spool = Spool::read()?;
    if spool.id != id {
        return Ok(());
    }
    let privacy = Config::load()?.privacy;
    if !privacy.shares_errors() && !privacy.shares_usage() {
        return delete();
    }
    spool.prune(privacy);
    for r in &mut spool.records {
        if r.seq <= through {
            r.sent = true;
        }
    }
    let mut sent = spool.records.iter().filter(|r| r.sent).count();
    spool.records.retain(|r| {
        if r.sent && sent > 20 {
            sent -= 1;
            false
        } else {
            true
        }
    });
    spool.save()
}

fn delete() -> Result<()> {
    let dir = dir()?;
    for name in [FILE, "reports.tmp"] {
        if let Err(error) = fs::remove_file(dir.join(name))
            && error.kind() != std::io::ErrorKind::NotFound
        {
            return Err(error.into());
        }
    }
    Ok(())
}

pub(crate) fn forget() -> Result<()> {
    let _lock = Lock::take()?;
    delete()
}
