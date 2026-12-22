//! Calls into Windows' shell that may wait: for a drive that sleeps, for another program, or for
//! an extension somebody installed.
use windows::{
    Win32::{
        System::Ole::{OleInitialize, OleUninitialize},
        UI::{
            Shell::{SHCreateThreadRef, SHSetThreadRef},
            WindowsAndMessaging::{DispatchMessageW, GetMessageW, MSG, TranslateMessage},
        },
    },
    core::Result,
};

/// Runs `work` on a named thread of its own that may use COM and OLE, so that a window never
/// waits for it. The thread stays while the shell still has something open on it, such as the
/// greeting to a program that starts slowly.
pub fn aside(name: &str, work: impl FnOnce() + Send + 'static) {
    let started = std::thread::Builder::new().name(name.into()).spawn(move || {
        if let Err(error) = in_apartment(work) {
            log::error!("talking to Windows' shell: {error}");
        }
    });
    if let Err(error) = started {
        log::error!("starting {name}: {error}");
    }
}

fn in_apartment(work: impl FnOnce()) -> Result<()> {
    let mut uses = 0;
    let mut thread = None;
    // SAFETY: balanced below on this thread. The shell counts in `uses` who still needs the
    // thread, and wakes it with a message when nobody does; it is read past the compiler.
    unsafe {
        OleInitialize(None)?;
        SHCreateThreadRef(&mut uses, &mut thread)?;
        SHSetThreadRef(thread.as_ref())?;
        work();
        SHSetThreadRef(None)?;
        drop(thread);
        let mut message = MSG::default();
        while (&raw const uses).read_volatile() > 0 && GetMessageW(&mut message, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
        OleUninitialize();
    }
    Ok(())
}

#[test]
fn the_thread_ends_with_its_work() {
    let (done, finished) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || in_apartment(move || done.send(()).unwrap()));
    finished.recv().unwrap();
    assert!(thread.join().unwrap().is_ok());
}
