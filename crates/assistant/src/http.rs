//! One blocking request through Windows' own HTTP client, which brings the proxy settings, TLS
//! and certificate checks with it.

use std::ffi::c_void;

use anyhow::{Context, Result, bail, ensure};
use windows::Win32::Networking::WinHttp::*;
use windows::core::{HSTRING, PCWSTR, w};

const MAX_RESPONSE: usize = 16 << 20;
const CONNECT_MS: i32 = 15_000;
/// A long answer arrives all at once, after minutes of silence.
const ANSWER_MS: i32 = 600_000;

pub struct Exchange<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub headers: &'a [(String, String)],
    pub body: &'a [u8],
}

pub struct Answer {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

struct Handle(*mut c_void);

impl Handle {
    fn new(raw: *mut c_void) -> Result<Self> {
        if raw.is_null() { Err(windows::core::Error::from_thread().into()) } else { Ok(Self(raw)) }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: an open WinHTTP handle that only this value owns.
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

/// `(https, host, port, path and query)`.
fn split(url: &str) -> Result<(bool, &str, u16, &str)> {
    let (scheme, rest) = url.split_once("://").context("not a URL")?;
    let secure = match scheme {
        "https" => true,
        "http" => false,
        _ => bail!("not an http address"),
    };
    let cut = rest.find('/').unwrap_or(rest.len());
    let (authority, path) = rest.split_at(cut);
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, port.parse()?),
        None => (authority, if secure { 443 } else { 80 }),
    };
    // Only a server on this PC may be asked without encryption.
    ensure!(secure || host == "127.0.0.1", "refusing an unencrypted connection");
    Ok((secure, host, port, if path.is_empty() { "/" } else { path }))
}

impl Exchange<'_> {
    pub fn run(&self) -> Result<Answer> {
        let (secure, host, port, path) = split(self.url)?;
        let headers: Vec<u16> = self.headers.iter()
            .filter(|(name, _)| !name.eq_ignore_ascii_case("host") && !name.eq_ignore_ascii_case("content-length"))
            .map(|(name, value)| format!("{name}: {value}\r\n"))
            .collect::<String>().encode_utf16().collect();
        // SAFETY: the handles are owned values, and every string and buffer outlives its call.
        unsafe {
            let session = Handle::new(WinHttpOpen(w!("glaze-assistant"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
            WinHttpSetTimeouts(session.0, CONNECT_MS, CONNECT_MS, ANSWER_MS, ANSWER_MS)?;
            let connection = Handle::new(WinHttpConnect(session.0, &HSTRING::from(host), port, 0))?;
            let flags = if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
            let request = Handle::new(WinHttpOpenRequest(
                connection.0, &HSTRING::from(self.method), &HSTRING::from(path), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags,
            ))?;
            // A redirect must never carry the key somewhere else.
            WinHttpSetOption(Some(request.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&WINHTTP_DISABLE_REDIRECTS.to_ne_bytes()))?;
            let length = self.body.len() as u32;
            let body = (length > 0).then_some(self.body.as_ptr().cast::<c_void>());
            WinHttpSendRequest(request.0, (!headers.is_empty()).then_some(&headers[..]), body, length, length, 0)?;
            WinHttpReceiveResponse(request.0, std::ptr::null_mut())?;
            let (mut status, mut size) = (0u32, 4u32);
            WinHttpQueryHeaders(
                request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(),
                Some((&raw mut status).cast()), &mut size, std::ptr::null_mut(),
            )?;
            Ok(Answer { status: status as u16, headers: response_headers(&request), body: read_body(&request)? })
        }
    }
}

fn response_headers(request: &Handle) -> Vec<(String, String)> {
    let mut size = 0u32;
    // SAFETY: the first call only asks for the size in bytes; the buffer then has that size.
    let raw = unsafe {
        let _ = WinHttpQueryHeaders(request.0, WINHTTP_QUERY_RAW_HEADERS_CRLF, PCWSTR::null(), None, &mut size, std::ptr::null_mut());
        let mut raw = vec![0u16; size as usize / 2 + 1];
        if WinHttpQueryHeaders(request.0, WINHTTP_QUERY_RAW_HEADERS_CRLF, PCWSTR::null(), Some(raw.as_mut_ptr().cast()), &mut size, std::ptr::null_mut()).is_err() {
            return Vec::new();
        }
        String::from_utf16_lossy(&raw[..size as usize / 2])
    };
    raw.lines().skip(1).filter_map(|line| line.split_once(':')).map(|(name, value)| (name.trim().to_owned(), value.trim().to_owned())).collect()
}

fn read_body(request: &Handle) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    let mut chunk = vec![0u8; 64 << 10];
    loop {
        let mut count = 0;
        // SAFETY: at most `chunk.len()` bytes are written into `chunk`.
        unsafe { WinHttpReadData(request.0, chunk.as_mut_ptr().cast(), chunk.len() as u32, &mut count)? };
        if count == 0 {
            return Ok(body);
        }
        body.extend_from_slice(&chunk[..count as usize]);
        ensure!(body.len() <= MAX_RESPONSE, "the answer is too large");
    }
}

pub fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut text = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let bits = group.iter().fold(0u32, |bits, &b| bits << 8 | u32::from(b)) << (8 * (3 - group.len()));
        for i in 0..4 {
            text.push(if i <= group.len() { LETTERS[(bits >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_split_and_plain_http_stays_on_this_pc() {
        assert_eq!(split("https://api.anthropic.com/v1/messages?beta=true").unwrap(), (true, "api.anthropic.com", 443, "/v1/messages?beta=true"));
        assert_eq!(split("http://127.0.0.1:11434/api/tags").unwrap(), (false, "127.0.0.1", 11434, "/api/tags"));
        assert!(split("http://example.com/").is_err());
    }

    #[test]
    fn base64_pads_like_everyone_elses() {
        for (plain, encoded) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(plain.as_bytes()), encoded);
        }
    }
}
