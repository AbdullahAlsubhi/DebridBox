//! Sparse part files on Windows NTFS (modeled on Mister Download Manager's `sparse.rs`).
//!
//! Extending a non-sparse file with `set_len(40 GB)` and writing at offset 35 GB makes Windows
//! NTFS synchronously zero-fill all 35 GB before `WriteFile` returns, freezing multi-connection
//! downloads at startup for minutes! Marking the `.debridpart` file sparse via `FSCTL_SET_SPARSE`
//! before `set_len` eliminates the zero-fill completely (writes at offset 35 GB complete in <1ms
//! and allocate only the written clusters). When resuming an older non-sparse `.debridpart` file,
//! we also punch unwritten segment holes with `FSCTL_SET_ZERO_DATA` so existing paused downloads
//! start instantly without allocating or zero-filling gigabytes. Once every byte is written, the
//! sparse attribute is cleared cleanly before renaming to the final file.

use std::fs::File;

/// Files smaller than 5 MiB don't need sparse allocation.
pub const MIN_SIZE: u64 = 5 * 1024 * 1024;

/// Marks `file` as sparse (`true`, before `set_len`) or normal (`false`, once fully written).
/// Returns `false` harmlessly on filesystems that do not support sparse files (e.g. FAT32/exFAT).
pub fn set(file: &File, sparse: bool) -> bool {
    imp::set(file, sparse)
}

/// Returns `true` if `file` currently carries the OS sparse file attribute.
pub fn is_sparse(file: &File) -> bool {
    imp::is_sparse(file)
}

/// Deallocates unwritten byte range `[start, end)` in a sparse file (`FSCTL_SET_ZERO_DATA` on Windows).
/// Never call on ranges that already hold downloaded bytes!
pub fn punch_hole(file: &File, start: u64, end: u64) -> bool {
    if end <= start {
        return false;
    }
    imp::punch_hole(file, start, end)
}

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::fs::File;
    use std::os::windows::fs::MetadataExt;
    use std::os::windows::io::AsRawHandle;

    /// `CTL_CODE(FILE_DEVICE_FILE_SYSTEM=9, 49, METHOD_BUFFERED=0, FILE_SPECIAL_ACCESS=0)`
    const FSCTL_SET_SPARSE: u32 = 0x0009_00C4;
    /// `CTL_CODE(FILE_DEVICE_FILE_SYSTEM=9, 50, METHOD_BUFFERED=0, FILE_WRITE_DATA=2)`
    const FSCTL_SET_ZERO_DATA: u32 = 0x0009_80C8;
    const FILE_ATTRIBUTE_SPARSE_FILE: u32 = 0x0200;

    #[repr(C)]
    struct FileSetSparseBuffer {
        set_sparse: u8,
    }

    #[repr(C)]
    struct FileZeroDataInformation {
        file_offset: i64,
        beyond_final_zero: i64,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn DeviceIoControl(
            h_device: *mut c_void,
            dw_io_control_code: u32,
            lp_in_buffer: *const c_void,
            n_in_buffer_size: u32,
            lp_out_buffer: *mut c_void,
            n_out_buffer_size: u32,
            lp_bytes_returned: *mut u32,
            lp_overlapped: *mut c_void,
        ) -> i32;
    }

    pub fn is_sparse(file: &File) -> bool {
        file.metadata()
            .map(|m| (m.file_attributes() & FILE_ATTRIBUTE_SPARSE_FILE) != 0)
            .unwrap_or(false)
    }

    pub fn set(file: &File, sparse: bool) -> bool {
        let input = FileSetSparseBuffer {
            set_sparse: u8::from(sparse),
        };
        let mut returned = 0u32;
        // SAFETY: `file` owns a valid Win32 file handle for the duration of this synchronous call;
        // `input` is a valid 1-byte `FILE_SET_SPARSE_BUFFER` struct on the stack; no output buffer
        // or overlapped structure is used.
        let ok = unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                FSCTL_SET_SPARSE,
                (&input as *const FileSetSparseBuffer).cast(),
                std::mem::size_of::<FileSetSparseBuffer>() as u32,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        ok != 0
    }

    pub fn punch_hole(file: &File, start: u64, end: u64) -> bool {
        let Ok(file_offset) = i64::try_from(start) else {
            return false;
        };
        let Ok(beyond_final_zero) = i64::try_from(end) else {
            return false;
        };
        let input = FileZeroDataInformation {
            file_offset,
            beyond_final_zero,
        };
        let mut returned = 0u32;
        // SAFETY: `file` owns a valid Win32 handle opened for write; `input` is a valid stack
        // `FILE_ZERO_DATA_INFORMATION` struct; synchronous call with null OVERLAPPED.
        let ok = unsafe {
            DeviceIoControl(
                file.as_raw_handle(),
                FSCTL_SET_ZERO_DATA,
                (&input as *const FileZeroDataInformation).cast(),
                std::mem::size_of::<FileZeroDataInformation>() as u32,
                std::ptr::null_mut(),
                0,
                &mut returned,
                std::ptr::null_mut(),
            )
        };
        ok != 0
    }
}

#[cfg(not(windows))]
mod imp {
    use std::fs::File;

    pub fn is_sparse(_file: &File) -> bool {
        true
    }

    pub fn set(_file: &File, _sparse: bool) -> bool {
        // POSIX filesystems (ext4, btrfs, xfs, APFS) already allocate holes sparsely on ftruncate.
        false
    }

    pub fn punch_hole(_file: &File, _start: u64, _end: u64) -> bool {
        false
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::fs::OpenOptions;
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::os::windows::ffi::OsStrExt;
    use std::time::Instant;

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCompressedFileSizeW(lp_file_name: *const u16, lp_file_size_high: *mut u32) -> u32;
    }

    fn allocated_bytes_on_disk(path: &std::path::Path) -> u64 {
        let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let mut high = 0u32;
        let low = unsafe { GetCompressedFileSizeW(wide.as_ptr(), &mut high) };
        ((high as u64) << 32) | (low as u64)
    }

    #[test]
    fn sparse_40gb_far_offset_write_is_instant_without_zero_fill() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("batman_40gb.debridpart");
        let mut f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)
            .unwrap();

        assert!(set(&f, true), "Expected FSCTL_SET_SPARSE to succeed on NTFS");
        assert!(is_sparse(&f));

        let started = Instant::now();
        // Simulate a 40 GiB Remux part file and write 256 KiB at offset 35 GiB (Worker 7)!
        let total_size: u64 = 40 * 1024 * 1024 * 1024;
        let far_offset: u64 = 35 * 1024 * 1024 * 1024;
        f.set_len(total_size).unwrap();
        f.seek(SeekFrom::Start(far_offset)).unwrap();
        f.write_all(&vec![0x5Au8; 256 * 1024]).unwrap();
        f.sync_data().unwrap();
        let elapsed = started.elapsed();

        let used_on_disk = allocated_bytes_on_disk(&path);
        assert!(
            used_on_disk < 64 * 1024 * 1024,
            "Sparse 40 GiB file should only allocate written clusters, not zero-fill 35 GiB! used={used_on_disk}"
        );
        assert!(
            elapsed.as_secs() < 2,
            "Far-offset write into 40 GiB sparse file must be instant, took {elapsed:?}"
        );

        f.set_len(0).unwrap();
        assert!(set(&f, false));
        assert!(!is_sparse(&f));
    }

    #[test]
    fn existing_non_sparse_40gb_file_converted_on_resume_preserves_data_and_is_instant() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("legacy_batman_40gb.debridpart");
        let head_written: u64 = 256 * 1024;

        // Simulate v0.5.1 creating a non-sparse large file and writing 256 KiB at offset 0.
        // Fall back to 2 GiB on space-constrained CI disks where a 40 GiB non-sparse preallocation
        // hits ERROR_DISK_FULL (112); 1.75 GiB still comfortably exceeds the 64 MiB allocation cap.
        let (total_size, far_offset) = {
            let mut f = OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(true)
                .open(&path)
                .unwrap();
            let sizes = match f.set_len(40 * 1024 * 1024 * 1024) {
                Ok(()) => (40 * 1024 * 1024 * 1024u64, 35 * 1024 * 1024 * 1024u64),
                Err(e)
                    if e.kind() == std::io::ErrorKind::StorageFull
                        || e.raw_os_error() == Some(112) =>
                {
                    let fallback_total = 2 * 1024 * 1024 * 1024u64;
                    f.set_len(fallback_total).unwrap();
                    (fallback_total, 1792 * 1024 * 1024u64)
                }
                Err(e) => panic!("unexpected set_len error: {e}"),
            };
            f.write_all(&vec![0x11u8; head_written as usize]).unwrap();
            f.sync_data().unwrap();
            sizes
        };

        // Simulate v0.5.2 opening it on resume: mark sparse, punch unwritten holes, write at 35 GiB!
        let started = Instant::now();
        let mut f = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        assert!(!is_sparse(&f));
        assert!(set(&f, true), "Expected FSCTL_SET_SPARSE on existing file");
        assert!(punch_hole(&f, head_written, total_size));
        f.seek(SeekFrom::Start(far_offset)).unwrap();
        f.write_all(&vec![0x22u8; 256 * 1024]).unwrap();
        f.sync_data().unwrap();
        let elapsed = started.elapsed();

        // Verify previously downloaded 256 KiB at offset 0 is 100% intact!
        let mut verify = vec![0u8; head_written as usize];
        f.seek(SeekFrom::Start(0)).unwrap();
        f.read_exact(&mut verify).unwrap();
        assert!(verify.iter().all(|&b| b == 0x11), "Existing bytes must remain untouched");

        let used_on_disk = allocated_bytes_on_disk(&path);
        println!(
            "Converted legacy 40 GiB file on resume: elapsed={elapsed:?}, allocated_on_disk={used_on_disk} bytes"
        );
        assert!(
            used_on_disk < 64 * 1024 * 1024,
            "Expected < 64 MiB allocated after punching unwritten holes, got {used_on_disk}"
        );
        assert!(
            elapsed.as_secs() < 2,
            "Far-offset write after sparse conversion must be instant, took {elapsed:?}"
        );
    }
}
