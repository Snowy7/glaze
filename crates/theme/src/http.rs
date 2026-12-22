//! One plain HTTPS download, for [`crate::media`].

use anyhow::{Context, Result, bail, ensure};
use windows::Win32::Networking::WinHttp::*;
use windows::core::{Error, HSTRING, PCWSTR, w};

struct Handle(*mut std::ffi::c_void);

impl Handle {
    fn new(raw: *mut std::ffi::c_void) -> Result<Self> {
        ensure!(!raw.is_null(), said(Error::from_thread()));
        Ok(Self(raw))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: each owned handle is closed once.
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// What went wrong, in words for a person.
fn said(error: Error) -> anyhow::Error {
    match error.code().0 as u32 & 0xffff {
        ERROR_WINHTTP_NAME_NOT_RESOLVED | ERROR_WINHTTP_CANNOT_CONNECT => {
            anyhow::anyhow!("There is no internet connection")
        }
        ERROR_WINHTTP_TIMEOUT | ERROR_WINHTTP_CONNECTION_ERROR => {
            anyhow::anyhow!("The connection was lost")
        }
        _ => anyhow::Error::new(error).context("The download failed"),
    }
}

/// Hands the body of `https://{host}{path}` to `sink`, piece by piece.
pub fn get(host: &str, path: &str, sink: &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()> {
    let (host, path) = (HSTRING::from(host), HSTRING::from(path));
    // SAFETY: synchronous requests; the strings, the buffer and the handles outlive the calls.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            w!("glaze/1"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            None,
            None,
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 20_000).map_err(said)?;
        let connection = Handle::new(WinHttpConnect(
            session.0,
            PCWSTR(host.as_ptr()),
            INTERNET_DEFAULT_HTTPS_PORT,
            0,
        ))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0,
            w!("GET"),
            PCWSTR(path.as_ptr()),
            None,
            None,
            std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(said)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(said)?;
        let (mut status, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            None,
            Some((&raw mut status).cast()),
            &mut size,
            std::ptr::null_mut(),
        )
        .context("The download failed")?;
        if status != 200 {
            bail!("The server answered {status}");
        }
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let mut read = 0;
            WinHttpReadData(
                request.0,
                buffer.as_mut_ptr().cast(),
                buffer.len() as u32,
                &mut read,
            )
            .map_err(said)?;
            if read == 0 {
                return Ok(());
            }
            sink(&buffer[..read as usize])?;
        }
    }
}
