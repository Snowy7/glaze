//! The person's API key, kept by Windows' Credential Manager and never in a settings file.

use anyhow::{Result, ensure};
use windows::Win32::Security::Credentials::{
    CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree, CredReadW, CredWriteW,
};
use windows::core::{PCWSTR, PWSTR, w};

const TARGET: PCWSTR = w!("glaze/assistant/claude");

pub fn save_key(key: &str) -> Result<()> {
    let key = key.trim();
    ensure!(key.starts_with("sk-ant-") && key.len() <= 1024 && key.is_ascii(), "That doesn't look like a Claude API key. They start with sk-ant-.");
    let mut bytes = key.as_bytes().to_vec();
    let credential = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(TARGET.0.cast_mut()),
        CredentialBlobSize: bytes.len() as u32,
        CredentialBlob: bytes.as_mut_ptr(),
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        ..Default::default()
    };
    // SAFETY: Windows only reads the target name and the blob, both alive for this call.
    let saved = unsafe { CredWriteW(&credential, 0) };
    bytes.fill(0);
    Ok(saved?)
}

/// For `glaze-assistant` only: apps never need the key itself.
pub fn read_key() -> Option<String> {
    let mut found = std::ptr::null_mut();
    // SAFETY: Windows allocates the credential; it is copied, then freed exactly once.
    unsafe {
        CredReadW(TARGET, CRED_TYPE_GENERIC, None, &mut found).ok()?;
        let credential = &*found;
        let bytes = std::slice::from_raw_parts(credential.CredentialBlob, credential.CredentialBlobSize as usize).to_vec();
        CredFree(found.cast());
        String::from_utf8(bytes).ok()
    }
}

pub fn has_key() -> bool {
    read_key().is_some()
}

pub fn forget_key() -> Result<()> {
    if has_key() {
        // SAFETY: a constant target name.
        unsafe { CredDeleteW(TARGET, CRED_TYPE_GENERIC, None)? };
    }
    Ok(())
}
