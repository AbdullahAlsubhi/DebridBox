//! OS keychain / Windows Credential Manager secret storage (zero extra crates).
//!
//! On Windows, stores API tokens as generic per-user credentials via `advapi32.dll`
//! (`CredWriteW` / `CredReadW` / `CredDeleteW`) and replaces the SQLite value with `SENTINEL`.
//! On Android and other platforms where app-private sandbox storage is already used, gracefully
//! reports `is_supported() == false` so SQLite continues working seamlessly.

pub const SENTINEL: &str = "__DEBRIDRELAY_KEYCHAIN__";
pub const LEGACY_SENTINEL: &str = "__DEBRIDBOX_KEYCHAIN__";

/// Returns `true` if `val` is either the current or legacy keychain sentinel.
pub fn is_sentinel(val: &str) -> bool {
    val == SENTINEL || val == LEGACY_SENTINEL
}

/// Returns `true` when OS-native credential storage is active on this platform.
/// Disabled under `#[cfg(test)]` so automated unit tests never touch real user credentials.
pub fn is_supported() -> bool {
    !cfg!(test) && imp::is_supported()
}

/// Saves `value` under `DebridRelay/<name>`. Deletes the credential if `value` is empty.
/// Returns `true` if persisted in the OS keychain (so the caller can store `SENTINEL` in SQLite).
pub fn save_secret(name: &str, value: &str) -> bool {
    if !is_supported() {
        return false;
    }
    let trimmed = value.trim();
    if trimmed.is_empty() {
        imp::delete(name);
        return false;
    }
    imp::write(name, trimmed)
}

/// Reads the secret stored under `DebridRelay/<name>`, if present.
pub fn read_secret(name: &str) -> Option<String> {
    if !is_supported() {
        return None;
    }
    imp::read(name)
}

/// Removes the secret stored under `DebridRelay/<name>`.
pub fn delete_secret(name: &str) {
    if !is_supported() {
        return;
    }
    imp::delete(name);
}

#[cfg(windows)]
mod imp {
    use std::ffi::{c_void, OsStr};
    use std::os::windows::ffi::OsStrExt;

    const CRED_TYPE_GENERIC: u32 = 1;
    const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;

    #[repr(C)]
    struct FileTime {
        dw_low_date_time: u32,
        dw_high_date_time: u32,
    }

    #[repr(C)]
    struct CredentialW {
        flags: u32,
        cred_type: u32,
        target_name: *mut u16,
        comment: *mut u16,
        last_written: FileTime,
        credential_blob_size: u32,
        credential_blob: *mut u8,
        persist: u32,
        attribute_count: u32,
        attributes: *mut c_void,
        target_alias: *mut u16,
        user_name: *mut u16,
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn CredWriteW(credential: *const CredentialW, flags: u32) -> i32;
        fn CredReadW(
            target_name: *const u16,
            cred_type: u32,
            flags: u32,
            credential: *mut *mut CredentialW,
        ) -> i32;
        fn CredDeleteW(target_name: *const u16, cred_type: u32, flags: u32) -> i32;
        fn CredFree(buffer: *mut c_void);
    }

    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    fn target(name: &str) -> String {
        format!("DebridRelay/{name}")
    }

    fn legacy_target(name: &str) -> String {
        format!("DebridBox/{name}")
    }

    fn read_raw(target_name: &str) -> Option<String> {
        let tgt = wide(target_name);
        let mut ptr: *mut CredentialW = std::ptr::null_mut();
        let ok = unsafe { CredReadW(tgt.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) };
        if ok == 0 || ptr.is_null() {
            return None;
        }
        let res = unsafe {
            let cred = &*ptr;
            if cred.credential_blob.is_null() || cred.credential_blob_size == 0 {
                None
            } else {
                let slice = std::slice::from_raw_parts(
                    cred.credential_blob,
                    cred.credential_blob_size as usize,
                );
                String::from_utf8(slice.to_vec()).ok()
            }
        };
        unsafe { CredFree(ptr.cast()) };
        res
    }

    pub fn is_supported() -> bool {
        true
    }

    pub fn write(name: &str, value: &str) -> bool {
        let bytes = value.as_bytes();
        // Windows Credential Manager generic blob limit is 2560 bytes.
        if bytes.len() > 2560 {
            return false;
        }
        let mut tgt = wide(&target(name));
        let mut user = wide("DebridRelay");
        let mut blob = bytes.to_vec();
        let cred = CredentialW {
            flags: 0,
            cred_type: CRED_TYPE_GENERIC,
            target_name: tgt.as_mut_ptr(),
            comment: std::ptr::null_mut(),
            last_written: FileTime {
                dw_low_date_time: 0,
                dw_high_date_time: 0,
            },
            credential_blob_size: blob.len() as u32,
            credential_blob: blob.as_mut_ptr(),
            persist: CRED_PERSIST_LOCAL_MACHINE,
            attribute_count: 0,
            attributes: std::ptr::null_mut(),
            target_alias: std::ptr::null_mut(),
            user_name: user.as_mut_ptr(),
        };
        let ok = unsafe { CredWriteW(&cred, 0) };
        ok != 0
    }

    pub fn read(name: &str) -> Option<String> {
        if let Some(val) = read_raw(&target(name)) {
            return Some(val);
        }
        // Seamless one-time migration from legacy DebridBox Credential Manager entries
        if let Some(legacy_val) = read_raw(&legacy_target(name)) {
            let _ = write(name, &legacy_val);
            return Some(legacy_val);
        }
        None
    }

    pub fn delete(name: &str) {
        for t in [target(name), legacy_target(name)] {
            let tgt = wide(&t);
            unsafe {
                let _ = CredDeleteW(tgt.as_ptr(), CRED_TYPE_GENERIC, 0);
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn is_supported() -> bool {
        false
    }

    pub fn write(_name: &str, _value: &str) -> bool {
        false
    }

    pub fn read(_name: &str) -> Option<String> {
        None
    }

    pub fn delete(_name: &str) {}
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn windows_credential_manager_roundtrip() {
        let key = format!("test-debridrelay-{}", uuid::Uuid::new_v4());
        assert!(imp::write(&key, "tb_secret_token_12345"));
        assert_eq!(imp::read(&key).as_deref(), Some("tb_secret_token_12345"));
        imp::delete(&key);
        assert_eq!(imp::read(&key), None);
    }
}
