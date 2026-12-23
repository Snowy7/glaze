use anyhow::{Context, Result, ensure};
use windows::{
    Win32::{
        Foundation::{ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, RPC_E_CHANGED_MODE},
        Security::Authentication::Identity::{GetUserNameExW, NameSamCompatible},
        System::{Com::*, TaskScheduler::*, Variant::VARIANT},
    },
    core::{BSTR, Interface, PWSTR},
};

struct Apartment(bool);
impl Drop for Apartment {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: balances this thread's successful initialization.
            unsafe { CoUninitialize() }
        }
    }
}

fn scheduler<T>(work: impl FnOnce(&ITaskService, &ITaskFolder, &str) -> Result<T>) -> Result<T> {
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    // SAFETY: the buffer holds len UTF-16 units. COM pointers drop before the apartment.
    unsafe {
        ensure!(
            GetUserNameExW(NameSamCompatible, Some(PWSTR(buf.as_mut_ptr())), &mut len),
            "Windows could not find your account."
        );
        let user = String::from_utf16_lossy(&buf[..len as usize]);
        let hr = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        if hr != RPC_E_CHANGED_MODE {
            hr.ok()?
        }
        let _guard = Apartment(hr.is_ok());
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let nil = VARIANT::default();
        service.Connect(&nil, &nil, &nil, &nil)?;
        let root = service.GetFolder(&BSTR::from("\\"))?;
        work(&service, &root, &user)
    }
}

fn register(
    service: &ITaskService,
    root: &ITaskFolder,
    user: &str,
    path: &BSTR,
    at: i64,
    args: &str,
) -> Result<()> {
    let utc = chrono::DateTime::from_timestamp_millis(at + 999).context("Time out of range.")?;
    let start = utc.format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let exe = std::env::current_exe()?;
    // SAFETY: the caller owns these COM interfaces and all strings live through the call.
    unsafe {
        let def = service.NewTask(0)?;
        let principal = def.Principal()?;
        principal.SetUserId(&BSTR::from(user))?;
        principal.SetLogonType(TASK_LOGON_INTERACTIVE_TOKEN)?;
        principal.SetRunLevel(TASK_RUNLEVEL_LUA)?;
        let settings = def.Settings()?;
        settings.SetDisallowStartIfOnBatteries(false.into())?;
        settings.SetStopIfGoingOnBatteries(false.into())?;
        settings.SetWakeToRun(true.into())?;
        settings.SetStartWhenAvailable(true.into())?;
        settings.SetExecutionTimeLimit(&BSTR::from("PT3M"))?;
        settings.SetEnabled((!cfg!(test)).into())?;
        def.Triggers()?
            .Create(TASK_TRIGGER_TIME)?
            .SetStartBoundary(&BSTR::from(start.as_str()))?;
        let exec = def
            .Actions()?
            .Create(TASK_ACTION_EXEC)?
            .cast::<IExecAction>()?;
        exec.SetPath(&BSTR::from(exe.to_string_lossy().as_ref()))?;
        exec.SetArguments(&BSTR::from(args))?;
        root.RegisterTaskDefinition(
            path,
            &def,
            TASK_CREATE_OR_UPDATE.0,
            &VARIANT::from(user),
            &VARIANT::default(),
            TASK_LOGON_INTERACTIVE_TOKEN,
            &VARIANT::default(),
        )?;
    }
    Ok(())
}

pub fn set(id: u64, due: Option<i64>) -> Result<()> {
    scheduler(|service, root, user| {
        let name = format!(r"Glaze\Clock\{}-{id}", user.replace('\\', "-"));
        let path = BSTR::from(name.as_str());
        if let Some(at) = due {
            return register(
                service,
                root,
                user,
                &path,
                at,
                &format!("--inactive --ring {id}"),
            );
        }
        // SAFETY: root and path are owned for the duration of the call.
        if let Err(e) = unsafe { root.DeleteTask(&path, 0) }
            && ![
                ERROR_FILE_NOT_FOUND.to_hresult(),
                ERROR_PATH_NOT_FOUND.to_hresult(),
            ]
            .contains(&e.code())
        {
            return Err(e.into());
        }
        Ok(())
    })
    .context("Windows could not update the reminder. Check Task Scheduler.")
}

#[test]
#[ignore = "creates one disabled task in Glaze Test"]
fn task_round_trip() -> Result<()> {
    scheduler(|service, root, user| {
        let name = format!(
            r"Glaze\Test\clock-{}-{}",
            std::process::id(),
            crate::time::now()
        );
        let path = BSTR::from(name.as_str());
        // SAFETY: COM interfaces live on this thread. Remove only the test's own empty folders.
        unsafe {
            let folders = [BSTR::from("Glaze"), BSTR::from(r"Glaze\Test")];
            let existed = folders.each_ref().map(|f| root.GetFolder(f).is_ok());
            register(
                service,
                root,
                user,
                &path,
                crate::time::now() + 86400000,
                "--list",
            )?;
            let read = root.GetTask(&path).and_then(|task| task.Enabled());
            root.DeleteTask(&path, 0)?;
            for (folder, was_there) in folders.iter().zip(existed).rev() {
                if !was_there {
                    let _ = root.DeleteFolder(folder, 0);
                }
            }
            ensure!(!read?.as_bool());
            ensure!(root.GetTask(&path).is_err());
        }
        Ok(())
    })
}
