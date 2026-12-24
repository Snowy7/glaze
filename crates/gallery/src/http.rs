//! The theme downloader's synchronous WinHTTP loop, with redirects, cookies and
//! automatic authentication disabled. Every supported endpoint serves its own bytes.
use std::sync::atomic::AtomicBool;

use anyhow::{Context, Result, bail, ensure};
use windows::Win32::Networking::WinHttp::*;
use windows::core::{Error, HSTRING, PCWSTR, w};

pub fn encode(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(byte.into()),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

struct Handle(*mut std::ffi::c_void);

impl Handle {
    fn new(raw: *mut std::ffi::c_void) -> Result<Self> {
        if raw.is_null() {
            return Err(said(Error::from_thread()));
        }
        Ok(Self(raw))
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: each owned handle is closed once.
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

fn said(error: Error) -> anyhow::Error {
    match error.code().0 as u32 & 0xffff {
        ERROR_WINHTTP_NAME_NOT_RESOLVED | ERROR_WINHTTP_CANNOT_CONNECT => {
            anyhow::anyhow!("Could not reach the site. Check your connection.")
        }
        ERROR_WINHTTP_TIMEOUT | ERROR_WINHTTP_CONNECTION_ERROR => {
            anyhow::anyhow!("The connection timed out. Try again later.")
        }
        _ => anyhow::Error::new(error).context("The download failed"),
    }
}

pub fn endpoint(url: &str) -> Result<(&str, &str)> {
    let rest = url.strip_prefix("https://").context("Expected a secure link")?;
    let (host, path) = rest.split_at(rest.find('/').context("Missing path")?);
    ensure!(
        matches!(host, "commons.wikimedia.org" | "thumb.wikimedia.org" | "upload.wikimedia.org"
            | "wallhaven.cc" | "w.wallhaven.cc" | "th.wallhaven.cc")
            && path.len() <= 4096 && path.bytes().all(|b| b.is_ascii_graphic())
            && !path.contains(['\\', '#']),
        "Unexpected download address"
    );
    Ok((host, path))
}

pub fn bytes(url: &str, limit: u64, cancel: &AtomicBool) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    get(url, limit, cancel, &mut |piece, _| {
        bytes.extend_from_slice(piece);
        Ok(())
    })?;
    Ok(bytes)
}

pub type Sink<'a> = &'a mut dyn FnMut(&[u8], Option<u64>) -> Result<()>;

pub fn get(url: &str, limit: u64, cancel: &AtomicBool, sink: Sink<'_>) -> Result<()> {
    super::active(cancel)?;
    let (host, path) = endpoint(url)?;
    let agent = if host.ends_with(".wikimedia.org") {
        concat!("Glaze/", env!("CARGO_PKG_VERSION"), " (https://github.com/Snowy7/glaze)")
    } else {
        "Glaze/1"
    };
    let agent = HSTRING::from(agent);
    let (host, path) = (HSTRING::from(host), HSTRING::from(path));
    // SAFETY: synchronous requests. The strings, buffers and handles outlive every call.
    unsafe {
        let session = Handle::new(WinHttpOpen(
            PCWSTR(agent.as_ptr()), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, None, None, 0,
        ))?;
        WinHttpSetTimeouts(session.0, 5000, 5000, 5000, 10000).map_err(said)?;
        let connection = Handle::new(WinHttpConnect(
            session.0, PCWSTR(host.as_ptr()), INTERNET_DEFAULT_HTTPS_PORT, 0,
        ))?;
        let request = Handle::new(WinHttpOpenRequest(
            connection.0, w!("GET"), PCWSTR(path.as_ptr()), None, None, std::ptr::null(),
            WINHTTP_FLAG_SECURE,
        ))?;
        let disabled = WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_AUTHENTICATION;
        WinHttpSetOption(Some(request.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&disabled.to_ne_bytes()))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(said)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(said)?;
        let header = |name| {
            let (mut value, mut size) = (0u32, 4u32);
            WinHttpQueryHeaders(request.0, name | WINHTTP_QUERY_FLAG_NUMBER, None,
                Some((&raw mut value).cast()), &mut size, std::ptr::null_mut())?;
            windows::core::Result::Ok(value)
        };
        match header(WINHTTP_QUERY_STATUS_CODE).map_err(said)? {
            200 => {}
            429 => bail!("Too many searches at once. Try again in a minute."),
            300..400 => bail!("The site redirected the download. Glaze stopped it."),
            404 => bail!("The site no longer has this file."),
            status => bail!("The site returned HTTP {status}. Try again later."),
        }
        let length = header(WINHTTP_QUERY_CONTENT_LENGTH).ok().map(u64::from);
        ensure!(length.is_none_or(|n| n <= limit), "The file is too large");
        let mut buffer = vec![0u8; 64 * 1024];
        let mut got = 0u64;
        loop {
            super::active(cancel)?;
            let mut read = 0;
            WinHttpReadData(request.0, buffer.as_mut_ptr().cast(), buffer.len() as u32, &mut read).map_err(said)?;
            if read == 0 {
                ensure!(got > 0 && length.is_none_or(|n| got == n), "The download was incomplete");
                return Ok(());
            }
            got += u64::from(read);
            ensure!(got <= limit, "The file is too large");
            sink(&buffer[..read as usize], length)?;
        }
    }
}
