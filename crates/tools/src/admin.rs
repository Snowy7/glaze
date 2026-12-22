use crate::{devices, disks, registry};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use windows::{
    Win32::{
        Foundation::*,
        System::Threading::*,
        UI::{Shell::*, WindowsAndMessaging::SW_HIDE},
    },
    core::{HSTRING, Owned, PCWSTR, w},
};
#[derive(Clone, Serialize, Deserialize)]
pub enum Task {
    Registry(Vec<registry::Change>),
    Device(devices::Action, String, String),
    Disk(disks::Request),
    System(crate::system::Change),
}
impl Task {
    pub fn run(&self) -> Result<bool> {
        if let Task::System(change) = self {
            if change.page == crate::app::Page::Scheduled {
                match change.apply() {
                    Err(e)
                        if e.downcast_ref::<std::io::Error>()
                            .is_some_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied) => {}
                    other => return other.map(|()| false),
                }
            } else if !change.admin() {
                return change.apply().map(|()| false);
            }
        }
        if let Task::Registry(plan) = self {
            match registry::execute(plan) {
                Err(e)
                    if e.downcast_ref::<windows::core::Error>()
                        .is_some_and(|e| e.code() == ERROR_ACCESS_DENIED.to_hresult()) => {}
                other => return other.map(|()| false),
            }
        }
        let exe = HSTRING::from(std::env::current_exe()?.as_path());
        let data = glaze_agent::base64(&serde_json::to_vec(self)?);
        ensure!(
            data.len() < 30000,
            "Too much data for one administrator request. Split the change into smaller edits."
        );
        let params = HSTRING::from(format!("--apply {data}"));
        let mut launch = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as _,
            fMask: SEE_MASK_NOCLOSEPROCESS,
            lpVerb: w!("runas"),
            lpFile: PCWSTR(exe.as_ptr()),
            lpParameters: PCWSTR(params.as_ptr()),
            nShow: SW_HIDE.0,
            ..Default::default()
        };
        // SAFETY: base64 is one argument, delivered directly to this executable. The child revalidates its target.
        unsafe {
            ShellExecuteExW(&mut launch)?;
            let h = Owned::new(launch.hProcess);
            ensure!(
                WaitForSingleObject(*h, INFINITE) == WAIT_OBJECT_0,
                "Refresh to check the result."
            );
            let mut code = 0;
            GetExitCodeProcess(*h, &mut code)?;
            ensure!(
                matches!(code, 0 | 2),
                "Windows declined the change. Check permissions and refresh the list."
            );
            Ok(code == 2)
        }
    }
}
pub fn apply(data: &str) -> Result<bool> {
    match serde_json::from_slice(&glaze_agent::from_base64(data)?)? {
        Task::Device(action, id, folder) => devices::execute(action, &id, &folder),
        Task::Registry(plan) => registry::execute(&plan).map(|()| false),
        Task::System(change) => change.apply().map(|()| false),
        Task::Disk(req) => req.execute().map(|()| false),
    }
}
