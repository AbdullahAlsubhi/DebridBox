//! Cross-platform free disk space & FAT32 4 GiB preflight checks (modeled on MDM's `disk.rs`).

use std::path::Path;

/// Extra safety headroom kept free on the target volume (128 MiB).
pub const SAFETY_MARGIN_BYTES: u64 = 128 * 1024 * 1024;
/// Maximum single file size on FAT32 / VFAT / MSDOS volumes (4 GiB - 1 byte).
pub const FAT32_MAX_FILE_BYTES: u64 = (4 * 1024 * 1024 * 1024) - 1;

#[derive(Debug, Clone)]
pub struct VolumeInfo {
    pub free_bytes: u64,
    pub total_bytes: u64,
    pub file_system: Option<String>,
}

/// Returns `true` if `fs` is a FAT32-family filesystem with a 4 GiB - 1 single-file size cap.
pub fn is_fat32(fs: Option<&str>) -> bool {
    let Some(name) = fs else {
        return false;
    };
    matches!(
        name.trim().to_ascii_uppercase().as_str(),
        "FAT32" | "FAT" | "FAT16" | "FAT12" | "VFAT" | "MSDOS"
    )
}

/// Walks up to the nearest existing ancestor directory and queries volume space & filesystem type.
pub fn volume_info(path: &Path) -> Option<VolumeInfo> {
    let mut cur = Some(path);
    while let Some(p) = cur {
        if p.exists() {
            let dir = if p.is_dir() { p } else { p.parent()? };
            return imp::volume_info(dir);
        }
        cur = p.parent();
    }
    None
}

/// Returns the actual on-disk allocated bytes for `path` (handles Windows sparse files via
/// `GetCompressedFileSizeW` so resuming a 40 GiB sparse `.debridpart` reports only written clusters).
pub fn allocated_file_bytes(path: &Path) -> u64 {
    imp::allocated_file_bytes(path)
}

/// Evaluates whether `vol` can hold `needed_bytes` (subtracting `already_allocated_bytes` already
/// residing on disk for a resumed file). Returns `Ok(())` or a clear user-facing error message.
pub fn validate_volume(
    vol: &VolumeInfo,
    needed_bytes: u64,
    already_allocated_bytes: u64,
) -> std::result::Result<(), String> {
    if needed_bytes == 0 {
        return Ok(());
    }
    if is_fat32(vol.file_system.as_deref()) && needed_bytes > FAT32_MAX_FILE_BYTES {
        let fs_label = vol.file_system.as_deref().unwrap_or("FAT32");
        return Err(format!(
            "File is {:.2} GB, which exceeds the 4 GB single-file limit on this {fs_label} drive. Choose an NTFS or exFAT folder.",
            needed_bytes as f64 / (1024.0 * 1024.0 * 1024.0)
        ));
    }
    let remaining = needed_bytes.saturating_sub(already_allocated_bytes);
    let required = remaining.saturating_add(SAFETY_MARGIN_BYTES);
    if required > vol.free_bytes {
        return Err(format!(
            "Not enough free disk space: need {:.2} GB (plus 128 MB margin), but only {:.2} GB is available.",
            remaining as f64 / (1024.0 * 1024.0 * 1024.0),
            vol.free_bytes as f64 / (1024.0 * 1024.0 * 1024.0)
        ));
    }
    Ok(())
}

/// Checks disk space & FAT32 limit for `path`. If the OS cannot report volume info (e.g. virtual
/// mount), returns `Ok(())` so downloads are never falsely blocked.
pub fn check_space(
    path: &Path,
    needed_bytes: u64,
    already_allocated_bytes: u64,
) -> std::result::Result<(), String> {
    if needed_bytes == 0 {
        return Ok(());
    }
    let Some(vol) = volume_info(path) else {
        return Ok(());
    };
    validate_volume(&vol, needed_bytes, already_allocated_bytes)
}

#[cfg(windows)]
mod imp {
    use super::VolumeInfo;
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    const INVALID_FILE_SIZE: u32 = u32::MAX;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetDiskFreeSpaceExW(
            lp_directory_name: *const u16,
            lp_free_bytes_available_to_caller: *mut u64,
            lp_total_number_of_bytes: *mut u64,
            lp_total_number_of_free_bytes: *mut u64,
        ) -> i32;

        fn GetVolumePathNameW(
            lpsz_file_name: *const u16,
            lpsz_volume_path_name: *mut u16,
            cch_buffer_length: u32,
        ) -> i32;

        fn GetVolumeInformationW(
            lp_root_path_name: *const u16,
            lp_volume_name_buffer: *mut u16,
            n_volume_name_size: u32,
            lp_volume_serial_number: *mut u32,
            lp_maximum_component_length: *mut u32,
            lp_file_system_flags: *mut u32,
            lp_file_system_name_buffer: *mut u16,
            n_file_system_name_size: u32,
        ) -> i32;

        fn GetCompressedFileSizeW(lp_file_name: *const u16, lp_file_size_high: *mut u32) -> u32;
        fn GetLastError() -> u32;
    }

    fn to_wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(Some(0)).collect()
    }

    pub fn volume_info(dir: &Path) -> Option<VolumeInfo> {
        let wide = to_wide(dir.as_os_str());
        let mut free_avail = 0u64;
        let mut total = 0u64;
        let mut _total_free = 0u64;
        let ok = unsafe {
            GetDiskFreeSpaceExW(
                wide.as_ptr(),
                &mut free_avail,
                &mut total,
                &mut _total_free,
            )
        };
        if ok == 0 {
            return None;
        }

        let mut root_buf = vec![0u16; 512];
        let mut file_system = None;
        let got_root = unsafe {
            GetVolumePathNameW(wide.as_ptr(), root_buf.as_mut_ptr(), root_buf.len() as u32)
        };
        if got_root != 0 {
            let mut fs_buf = [0u16; 64];
            let got_info = unsafe {
                GetVolumeInformationW(
                    root_buf.as_ptr(),
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    fs_buf.as_mut_ptr(),
                    fs_buf.len() as u32,
                )
            };
            if got_info != 0 {
                let len = fs_buf.iter().position(|&c| c == 0).unwrap_or(fs_buf.len());
                let name = String::from_utf16_lossy(&fs_buf[..len]);
                if !name.trim().is_empty() {
                    file_system = Some(name);
                }
            }
        }

        Some(VolumeInfo {
            free_bytes: free_avail,
            total_bytes: total,
            file_system,
        })
    }

    pub fn allocated_file_bytes(path: &Path) -> u64 {
        let wide = to_wide(path.as_os_str());
        let mut high = 0u32;
        let low = unsafe { GetCompressedFileSizeW(wide.as_ptr(), &mut high) };
        if low == INVALID_FILE_SIZE {
            let err = unsafe { GetLastError() };
            if err != 0 {
                return std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
            }
        }
        ((high as u64) << 32) | (low as u64)
    }
}

#[cfg(unix)]
mod imp {
    use super::VolumeInfo;
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;

    pub fn volume_info(dir: &Path) -> Option<VolumeInfo> {
        let c_path = CString::new(dir.as_os_str().as_bytes()).ok()?;
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        let rc = unsafe { libc::statvfs(c_path.as_ptr(), &mut st) };
        if rc != 0 {
            return None;
        }
        let frsize = if st.f_frsize > 0 {
            st.f_frsize as u64
        } else {
            st.f_bsize as u64
        };
        let free_bytes = (st.f_bavail as u64).saturating_mul(frsize);
        let total_bytes = (st.f_blocks as u64).saturating_mul(frsize);
        Some(VolumeInfo {
            free_bytes,
            total_bytes,
            file_system: None,
        })
    }

    pub fn allocated_file_bytes(path: &Path) -> u64 {
        std::fs::metadata(path)
            .map(|m| m.blocks().saturating_mul(512))
            .unwrap_or(0)
    }
}

#[cfg(not(any(windows, unix)))]
mod imp {
    use super::VolumeInfo;
    use std::path::Path;

    pub fn volume_info(_dir: &Path) -> Option<VolumeInfo> {
        None
    }

    pub fn allocated_file_bytes(path: &Path) -> u64 {
        std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fat32_rejects_files_over_4gb() {
        let vol = VolumeInfo {
            free_bytes: 64 * 1024 * 1024 * 1024,
            total_bytes: 64 * 1024 * 1024 * 1024,
            file_system: Some("FAT32".into()),
        };
        assert!(validate_volume(&vol, FAT32_MAX_FILE_BYTES, 0).is_ok());
        let err = validate_volume(&vol, FAT32_MAX_FILE_BYTES + 1, 0).unwrap_err();
        assert!(err.contains("FAT32"));
    }

    #[test]
    fn enforces_space_and_margin_with_already_allocated() {
        let vol = VolumeInfo {
            free_bytes: 2 * 1024 * 1024 * 1024, // 2 GiB free
            total_bytes: 100 * 1024 * 1024 * 1024,
            file_system: Some("NTFS".into()),
        };
        assert!(validate_volume(&vol, 3 * 1024 * 1024 * 1024, 0).is_err());
        assert!(validate_volume(
            &vol,
            3 * 1024 * 1024 * 1024,
            1536 * 1024 * 1024
        )
        .is_ok());
    }
}
