//! What Windows itself wrote down about our programs: every crash (Application Error) and every
//! program closed because it stopped answering (Application Hang), also when the program had no
//! chance to say anything. Only entries about programs in Glaze's own folder are looked at.
use crate::{Event, Frame, Process, SeenBy};
use anyhow::Result;
use std::{path::Path, time::Duration};
use windows::{
    Win32::System::EventLog::*,
    core::{HSTRING, w},
};

struct Handle(EVT_HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: each owned handle is closed once.
        let _ = unsafe { EvtClose(self.0) };
    }
}

/// The entries of the last `span`, as events.
pub(crate) fn since(span: Duration) -> Result<Vec<Event>> {
    let folder = std::env::current_exe()?;
    let folder = folder.parent().unwrap_or(Path::new(""));
    let query = HSTRING::from(format!(
        "*[System[(EventID=1000 or EventID=1002) and TimeCreated[timediff(@SystemTime) <= {}]]]",
        span.as_millis()
    ));
    let mut found = Vec::new();
    // SAFETY: the query and every entry are closed by their handles; the buffer is sized by the
    // first of the two calls that render an entry.
    unsafe {
        let results = Handle(EvtQuery(None, w!("Application"), &query, EvtQueryChannelPath.0)?);
        let mut next = [0isize; 16];
        let mut count = 0;
        while EvtNext(results.0, &mut next, 1_000, 0, &mut count).is_ok() {
            for &entry in &next[..count as usize] {
                let entry = Handle(EVT_HANDLE(entry));
                let (mut used, mut properties) = (0, 0);
                let _ = EvtRender(None, entry.0, EvtRenderEventXml.0, 0, None, &mut used, &mut properties);
                let mut text = vec![0u16; used as usize / 2 + 1];
                let size = text.len() as u32 * 2;
                if EvtRender(None, entry.0, EvtRenderEventXml.0, size, Some(text.as_mut_ptr().cast()), &mut used, &mut properties).is_ok() {
                    found.extend(event(&String::from_utf16_lossy(&text), folder));
                }
            }
        }
    }
    Ok(found)
}

/// One entry, if it is about a program in `folder`.
fn event(xml: &str, folder: &Path) -> Option<Event> {
    let hang = xml.contains(">1002</EventID>");
    let data: Vec<&str> = xml
        .split("<Data")
        .skip(1)
        .filter_map(|rest| rest.split_once('>')?.1.split_once("</Data>").map(|(value, _)| value))
        .collect();
    let path = Path::new(data.get(if hang { 5 } else { 10 })?);
    if !path.parent()?.as_os_str().eq_ignore_ascii_case(folder) {
        return None;
    }
    let process = Process::of_program(path.file_stem()?.to_str()?)?;
    if hang {
        return Some(Event::Froze { process, milliseconds: 0, over: false, stack: vec![], seen_by: SeenBy::Windows });
    }
    let code = u32::from_str_radix(data.get(6)?.trim_start_matches("0x"), 16).ok()?;
    let module = glaze_desktop::health::module_name(data.get(11).copied().unwrap_or_default());
    let offset = u64::from_str_radix(data.get(7)?.trim_start_matches("0x"), 16).ok()?;
    let at = if matches!(module.as_str(), "driver" | "other") { module } else { format!("{module}+{offset:#x}") };
    Some(Event::Crashed { process, code, stack: Frame::try_from(at).into_iter().collect(), seen_by: SeenBy::Windows })
}

#[test]
fn entries_about_our_programs_become_events() {
    let xml = |id: u32, data: &[&str]| {
        let data: String = data.iter().map(|value| format!("<Data Name='x'>{value}</Data>")).collect();
        format!("<Event><System><EventID Qualifiers='0'>{id}</EventID></System><EventData>{data}</EventData></Event>")
    };
    let folder = Path::new(r"C:\Users\alice\AppData\Local\Programs\Glaze");
    let crash = |path: &str| {
        xml(1000, &["glaze-files.exe", "0.5.0.0", "1", "x.dll", "0", "0", "c0000005", "00000000003fc665", "0x1", "0x2", path,
            r"C:\Users\alice\AppData\Local\Programs\Glaze\glaze_apps.dll", "id"])
    };
    let ours = event(&crash(r"C:\Users\alice\AppData\Local\Programs\Glaze\glaze-files.exe"), folder).unwrap();
    let json = serde_json::to_string(&ours).unwrap();
    assert!(json.contains(r#""process":"files""#) && json.contains("glaze_apps+0x3fc665") && json.contains("3221225477"), "{json}");
    assert!(!json.contains("alice"));
    assert!(event(&crash(r"C:\Program Files\Other\glaze-files.exe"), folder).is_none());
    let hang = xml(1002, &["glaze-studio.exe", "0.5.0.0", "1a", "2", "3", r"C:\Users\alice\AppData\Local\Programs\Glaze\glaze-studio.exe"]);
    assert!(matches!(event(&hang, folder), Some(Event::Froze { process: Process::Studio, over: false, .. })));
    // The real log can be read; what is in it differs from PC to PC.
    since(Duration::from_secs(60)).unwrap();
}
