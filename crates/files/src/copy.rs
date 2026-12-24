//! Independent SSD copies use separate shell operations, sharing one progress card.
//! Moves, virtual items and conflicts stay together for Windows to resolve.
use crate::{progress::{Dialog, Snapshot, STATE_CANCELLED}, shell::{self, Operation}};
use anyhow::Result;
use std::{collections::HashSet, path::Path, sync::{Arc, Mutex, atomic::{AtomicU8, Ordering}}};
use windows::{Win32::{Foundation::*, Storage::FileSystem::*, System::{IO::DeviceIoControl, Ioctl::*}}, core::HSTRING};

fn solid_state(letter: u8) -> bool {
    let drive = HSTRING::from(format!(r"\\.\{}:", letter as char));
    let query = STORAGE_PROPERTY_QUERY {
        PropertyId: StorageDeviceSeekPenaltyProperty,
        QueryType: PropertyStandardQuery,
        ..Default::default()
    };
    let mut info = DEVICE_SEEK_PENALTY_DESCRIPTOR::default();
    let mut returned = 0;
    // SAFETY: no access rights requested on this volume. The query, result
    // and byte count outlive the synchronous call. Close the handle once.
    unsafe {
        let Ok(handle) = CreateFileW(&drive, 0, FILE_SHARE_READ | FILE_SHARE_WRITE, None,
            OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None) else { return false };
        let result = DeviceIoControl(handle, IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&raw const query).cast()), size_of_val(&query) as u32,
            Some((&raw mut info).cast()), size_of_val(&info) as u32, Some(&mut returned), None);
        let _ = CloseHandle(handle);
        result.is_ok() && returned as usize >= size_of_val(&info) && !info.IncursSeekPenalty
    }
}

fn independent(paths: &[String], destination: &str, ssd: impl Fn(u8) -> bool) -> bool {
    use std::os::windows::fs::MetadataExt;
    let mut drives = HashSet::new();
    let mut names = HashSet::new();
    let mut local = |path: &str| match path.as_bytes() {
        [letter, b':', b'\\', ..] if letter.is_ascii_alphabetic() =>
            !drives.insert(letter.to_ascii_uppercase()) || ssd(*letter),
        _ => false,
    };
    paths.len() >= 4 && local(destination) && paths.iter().all(|path| {
        let file = Path::new(path);
        let Some(name) = file.file_name() else { return false };
        local(path) && !crate::trash::holds(path)
            && names.insert(name.to_string_lossy().to_lowercase())
            && file.symlink_metadata().is_ok_and(|m| m.is_file()
                && m.file_attributes() & (FILE_ATTRIBUTE_REPARSE_POINT.0 | FILE_ATTRIBUTE_OFFLINE.0) == 0)
            && matches!(Path::new(destination).join(name).try_exists(), Ok(false))
    })
}

pub fn run(
    operation: Operation, owner: usize, id: u64, labels: (&'static str, String, String),
    state: Arc<AtomicU8>, emit: impl Fn(Snapshot) + Send + Sync + 'static,
) -> Result<()> {
    let (verb, from, to) = labels;
    let jobs = match operation {
        Operation::Copy { paths, destination, moving: false } if independent(&paths, &destination, solid_state) => {
            let lanes = std::thread::available_parallelism().map_or(1, usize::from).min(4);
            paths.chunks(paths.len().div_ceil(lanes)).map(|chunk| Operation::Copy {
                paths: chunk.to_vec(), destination: destination.clone(), moving: false,
            }).collect::<Vec<_>>()
        }
        other => vec![other],
    };
    if jobs.len() == 1 {
        let _apartment = shell::Apartment::new()?;
        let dialog = Dialog::new(id, verb, from, to, state, emit);
        return shell::operate_with_dialog(jobs.into_iter().next().expect("one job"), HWND(owner as _), Some(dialog));
    }
    let totals = Arc::new(Mutex::new(vec![None::<Snapshot>; jobs.len()]));
    let emit = Arc::new(emit);
    std::thread::scope(|scope| -> Result<()> {
        let mut workers = Vec::new();
        for (i, job) in jobs.into_iter().enumerate() {
            let (totals, emit, state) = (totals.clone(), emit.clone(), state.clone());
            let (from, to) = (from.clone(), to.clone());
            workers.push(std::thread::Builder::new().name("files-copy".into()).spawn_scoped(scope, move || {
                let _apartment = shell::Apartment::new()?;
                let dialog = Dialog::new(id, verb, from, to, state.clone(), move |mut snap| {
                    let mut all = totals.lock().expect("copy progress");
                    all[i] = Some(snap.clone());
                    let jobs = || all.iter().flatten();
                    snap.done_bytes = jobs().map(|p| p.done_bytes).sum();
                    snap.total_bytes = jobs().map(|p| p.total_bytes).sum();
                    snap.done_items = jobs().map(|p| p.done_items).sum();
                    snap.total_items = jobs().map(|p| p.total_items).sum();
                    snap.speed_bps = jobs().map(|p| p.speed_bps).sum();
                    emit(snap);
                });
                let result = shell::operate_with_dialog(job, HWND(owner as _), Some(dialog));
                if result.is_err() { state.store(STATE_CANCELLED, Ordering::Relaxed); }
                result
            })?);
        }
        for worker in workers {
            worker.join().map_err(|_| anyhow::anyhow!("Copy worker stopped"))??;
        }
        Ok(())
    })
}

#[test]
fn conflicts_and_slow_drives_keep_one_shell_operation() -> Result<()> {
    let root = std::env::temp_dir().join(format!("glaze-copies-{}", std::process::id()));
    let dest = root.join("out");
    std::fs::create_dir_all(&dest)?;
    let mut files = Vec::new();
    for i in 0..8 {
        let file = root.join(format!("{i}.txt"));
        std::fs::write(&file, "data")?;
        files.push(file.to_string_lossy().into_owned());
    }
    let destination = dest.to_string_lossy().to_string();
    assert!(independent(&files, &destination, |_| true));
    assert!(!independent(&files, &destination, |_| false));
    std::fs::write(dest.join("7.txt"), "keep")?;
    assert!(!independent(&files, &destination, |_| true));
    std::fs::remove_dir_all(root)?;
    Ok(())
}
