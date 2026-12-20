//! Crash-safe atomic resume sidecar (`<dest>.debridmeta.json`) + cross-platform positioned I/O,
//! modeled directly on Mister Download Manager (`mdm_engine::state`).
//!
//! Invariant: `ResumeState::save` ALWAYS calls `part.sync_data()` BEFORE atomically replacing
//! `<dest>.debridmeta.json` (write `.tmp` -> `sync_all` -> `rename`). Therefore the saved
//! segment cursors NEVER claim bytes that aren't durably flushed to disk — even across an
//! abrupt process kill or power loss.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::downloader::planner::{Planner, SavedSegment};
use crate::models::DownloadTask;

pub const STATE_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResumeState {
    pub version: u32,
    /// Original URL supplied when the download was queued.
    pub url: String,
    /// Final resolved URL after HTTP redirects (used by segment workers).
    pub final_url: String,
    /// Final destination file path on disk.
    pub dest: PathBuf,
    /// Exact total file size in bytes.
    pub size: u64,
    #[serde(default)]
    pub etag: Option<String>,
    #[serde(default)]
    pub last_modified: Option<String>,
    /// Contiguous half-open segments tiling `[0, size)` where `[start, cursor)` is on disk.
    pub segments: Vec<SavedSegment>,
}

impl ResumeState {
    pub fn new(
        url: String,
        final_url: String,
        dest: PathBuf,
        size: u64,
        etag: Option<String>,
        last_modified: Option<String>,
        segments: Vec<SavedSegment>,
    ) -> Self {
        Self {
            version: STATE_VERSION,
            url,
            final_url,
            dest,
            size,
            etag,
            last_modified,
            segments,
        }
    }

    pub fn downloaded(&self) -> u64 {
        self.segments.iter().map(SavedSegment::downloaded).sum()
    }

    pub fn load(path: &Path) -> Option<Self> {
        let bytes = std::fs::read(path).ok()?;
        let state: Self = serde_json::from_slice(&bytes).ok()?;
        if state.version != STATE_VERSION || state.size == 0 {
            return None;
        }
        // Validate that segments strictly tile [0, size)
        Planner::resume(state.size, 1, &state.segments).ok()?;
        Some(state)
    }

    /// Flushes `part` to disk FIRST (`sync_data`), then atomically writes `<dest>.debridmeta.json`.
    pub fn save(
        &mut self,
        path: &Path,
        segments: Vec<SavedSegment>,
        part: &File,
    ) -> io::Result<()> {
        part.sync_data()?;
        self.segments = segments;
        self.write_atomic(path)
    }

    /// Atomically writes this state JSON via a sibling `.tmp` file + `sync_all` + retry rename.
    pub fn write_atomic(&self, path: &Path) -> io::Result<()> {
        let json = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut tmp_os = path.as_os_str().to_owned();
        tmp_os.push(".tmp");
        let tmp_path = PathBuf::from(tmp_os);

        {
            let mut f = OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&tmp_path)?;
            f.write_all(&json)?;
            f.sync_all()?;
        }

        if let Err(e) = retry_rename(&tmp_path, path) {
            let _ = std::fs::remove_file(&tmp_path);
            return Err(e);
        }
        Ok(())
    }

    /// Migrates a pre-v0.5.1 paused DebridRelay task (stored in SQLite with inclusive `SegmentProgress`)
    /// into a valid half-open `ResumeState`, provided `.debridpart` exists with matching size.
    pub fn from_legacy_task(task: &DownloadTask, part_path: &Path) -> Option<Self> {
        if task.total_bytes == 0 || task.segments.is_empty() || !part_path.exists() {
            return None;
        }
        let part_len = std::fs::metadata(part_path).ok()?.len();
        if part_len != task.total_bytes {
            return None;
        }
        let mut sorted = task.segments.clone();
        sorted.sort_by_key(|s| s.start);

        let mut saved = Vec::with_capacity(sorted.len());
        let mut expect = 0u64;
        for s in sorted {
            if s.start != expect || s.end < s.start {
                return None;
            }
            let end = s.end.saturating_add(1).min(task.total_bytes);
            let cursor = s.start.saturating_add(s.downloaded).min(end);
            saved.push(SavedSegment {
                start: s.start,
                cursor,
                end,
            });
            expect = end;
        }
        if expect != task.total_bytes {
            return None;
        }
        Planner::resume(task.total_bytes, 1, &saved).ok()?;
        Some(Self::new(
            task.url.clone(),
            task.url.clone(),
            PathBuf::from(&task.file_path),
            task.total_bytes,
            None,
            None,
            saved,
        ))
    }
}

pub fn part_file_path(file_path: &str) -> PathBuf {
    PathBuf::from(format!("{file_path}.debridpart"))
}

pub fn meta_file_path(file_path: &str) -> PathBuf {
    PathBuf::from(format!("{file_path}.debridmeta.json"))
}

/// Deterministic 128-bit FNV-1a hex digest used to map destination paths to flat filenames
/// inside an internal `states/` directory (e.g. Android `app_data_dir/states/` so atomic
/// sidecar renames never touch Android 11+ MediaProvider FUSE).
pub fn fnv1a_128_hex(bytes: &[u8]) -> String {
    const OFFSET_BASIS: u128 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d;
    const PRIME: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b;
    let mut hash = OFFSET_BASIS;
    for &b in bytes {
        hash ^= b as u128;
        hash = hash.wrapping_mul(PRIME);
    }
    format!("{hash:032x}")
}

/// Resolves the `.debridmeta.json` sidecar path.
/// When `state_dir` is `Some(dir)` (used on Android to keep atomic sidecar writes on private
/// internal ext4/f2fs storage instead of FUSE shared storage), stores `<dir>/<hash>.debridmeta.json`.
/// When `None` (Windows/macOS/Linux desktop), stores `<file_path>.debridmeta.json` alongside `.debridpart`.
pub fn meta_file_path_in(state_dir: Option<&Path>, file_path: &str) -> PathBuf {
    if let Some(dir) = state_dir {
        let hash = fnv1a_128_hex(file_path.as_bytes());
        dir.join(format!("{hash}.debridmeta.json"))
    } else {
        meta_file_path(file_path)
    }
}

/// Cross-platform positioned read of exactly `len` bytes starting at `at`.
pub fn read_exact_at(file: &File, mut at: u64, len: usize) -> io::Result<Vec<u8>> {
    let mut buf = vec![0u8; len];
    let mut got = 0usize;
    while got < len {
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_read(file, &mut buf[got..], at)?;
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::read_at(file, &mut buf[got..], at)?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "unexpected EOF reading overlap bytes from part file",
            ));
        }
        got += n;
        at += n as u64;
    }
    Ok(buf)
}

/// Cross-platform positioned write of all bytes in `data` starting at `at`.
pub fn write_all_at(file: &File, mut at: u64, mut data: &[u8]) -> io::Result<()> {
    while !data.is_empty() {
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_write(file, data, at)?;
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::write_at(file, data, at)?;
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "zero-byte positioned write to part file",
            ));
        }
        at += n as u64;
        data = &data[n..];
    }
    Ok(())
}

/// Retries `std::fs::rename` briefly on Windows where Defender / Search Indexer may transiently
/// hold a handle on newly written files (same strategy as MDM's `craft_atomic::retry_rename`).
/// On Android, falls back to copy+sync+remove if MediaProvider FUSE rejects a rename.
pub fn retry_rename(from: &Path, to: &Path) -> io::Result<()> {
    let mut last_err = None;
    for attempt in 0..8 {
        match std::fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                if attempt < 7 {
                    std::thread::sleep(Duration::from_millis(60 * (attempt as u64 + 1)));
                }
            }
        }
    }
    #[cfg(target_os = "android")]
    {
        if std::fs::copy(from, to).is_ok() {
            if let Ok(f) = OpenOptions::new().read(true).open(to) {
                let _ = f.sync_all();
            }
            let _ = std::fs::remove_file(from);
            return Ok(());
        }
    }
    Err(last_err.unwrap_or_else(|| io::Error::other("rename failed")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atomic_save_and_reload_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("movie.mkv");
        let part = part_file_path(&dest.to_string_lossy());
        let meta = meta_file_path(&dest.to_string_lossy());

        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .open(&part)
            .unwrap();
        file.set_len(200).unwrap();
        write_all_at(&file, 0, &[0xAB; 50]).unwrap();
        write_all_at(&file, 100, &[0xCD; 25]).unwrap();

        let mut st = ResumeState::new(
            "http://example.test/movie.mkv".into(),
            "http://cdn.example.test/movie.mkv".into(),
            dest.clone(),
            200,
            Some("\"abc\"".into()),
            None,
            vec![],
        );
        let segs = vec![
            SavedSegment { start: 0, cursor: 50, end: 100 },
            SavedSegment { start: 100, cursor: 125, end: 200 },
        ];
        st.save(&meta, segs, &file).unwrap();

        let loaded = ResumeState::load(&meta).unwrap();
        assert_eq!(loaded.downloaded(), 75);
        assert_eq!(loaded.etag.as_deref(), Some("\"abc\""));
        assert_eq!(read_exact_at(&file, 0, 50).unwrap(), vec![0xAB; 50]);
        assert_eq!(read_exact_at(&file, 100, 25).unwrap(), vec![0xCD; 25]);
    }

    #[test]
    fn hashed_state_dir_sidecar_is_deterministic_and_isolated() {
        let dir = tempfile::tempdir().unwrap();
        let states = dir.path().join("states");
        let a = meta_file_path_in(Some(&states), "/storage/emulated/0/Download/DebridRelay/movie1.mkv");
        let a2 = meta_file_path_in(Some(&states), "/storage/emulated/0/Download/DebridRelay/movie1.mkv");
        let b = meta_file_path_in(Some(&states), "/storage/emulated/0/Download/DebridRelay/movie2.mkv");
        assert_eq!(a, a2);
        assert_ne!(a, b);
        assert_eq!(a.parent(), Some(states.as_path()));
        assert!(a.to_string_lossy().ends_with(".debridmeta.json"));

        let fallback = meta_file_path_in(None, "/tmp/movie1.mkv");
        assert_eq!(fallback, PathBuf::from("/tmp/movie1.mkv.debridmeta.json"));
    }
}
