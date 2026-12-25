//! Optional HatchZip in-place archive extraction (modeled on Mister Download Manager's
//! `crates/extract/src/hatchzip.rs`) plus streaming SHA-256 / MD5 checksum verification.
//!
//! HatchZip (`https://hatchzip.dev`, MIT/Apache-2.0) extracts `.zip`, `.7z`, `.rar`, and `.tar`
//! **in place**, truncating finished parts off the archive as it extracts so large archives need
//! only ~1x disk space instead of 2x. Auto-extraction is strictly **OFF by default**.

use std::ffi::OsString;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use md5::Md5;
use sha2::{Digest, Sha256};

use crate::error::{DebridError, Result};
use crate::models::{ChecksumResult, HatchZipStatus};

/// Returns `true` when `path` has a supported HatchZip archive extension.
pub fn is_supported_archive(path: &Path) -> bool {
    let lower = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    lower.ends_with(".zip")
        || lower.ends_with(".7z")
        || lower.ends_with(".rar")
        || lower.ends_with(".tar")
        || lower.ends_with(".tar.gz")
        || lower.ends_with(".tgz")
        || lower.ends_with(".tar.xz")
        || lower.ends_with(".tar.zst")
}

/// Locates the `hatchzip` CLI binary: custom path -> beside exe (`bin/`) -> `PATH`.
pub fn find_hatchzip(custom_path: Option<&str>) -> Option<PathBuf> {
    if let Some(custom) = custom_path.map(str::trim).filter(|s| !s.is_empty()) {
        let p = PathBuf::from(custom);
        if p.is_file() {
            return Some(p);
        }
    }

    let bin_name = if cfg!(windows) {
        "hatchzip.exe"
    } else {
        "hatchzip"
    };

    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for candidate in [
                dir.join("bin").join(bin_name),
                dir.join("resources").join("bin").join(bin_name),
                dir.join(bin_name),
            ] {
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    let path_var = std::env::var_os("PATH")?;
    std::env::split_paths(&path_var)
        .map(|d| d.join(bin_name))
        .find(|p| p.is_file())
}

pub fn status(custom_path: Option<&str>) -> HatchZipStatus {
    match find_hatchzip(custom_path) {
        Some(p) => HatchZipStatus {
            available: true,
            path: Some(p.to_string_lossy().to_string()),
        },
        None => HatchZipStatus {
            available: false,
            path: None,
        },
    }
}

/// Whether HatchZip's sidecar progress file exists beside `archive`.
pub fn has_progress_file(archive: &Path) -> bool {
    let mut p = archive.as_os_str().to_owned();
    p.push(".hatchzip");
    std::fs::symlink_metadata(Path::new(&p)).is_ok()
}

/// Whether HatchZip reported that the archive (e.g. a solid RAR) cannot be extracted in place
/// without keeping the archive (`--keep-archive`).
pub fn is_not_in_place_error(stderr: &str) -> bool {
    stderr.contains("Run the command again with --keep-archive")
}

fn path_key(path: &Path, ignore_case: bool) -> Vec<u8> {
    if ignore_case {
        path.to_string_lossy().to_lowercase().into_bytes()
    } else {
        path.as_os_str().as_encoded_bytes().to_vec()
    }
}

/// Tracks in-place extraction runs started by DebridRelay itself so we never resume a stray
/// `.hatchzip` file that came bundled with a torrent.
pub struct HatchRuns {
    dir: PathBuf,
}

impl HatchRuns {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn record_file(&self, archive: &Path) -> PathBuf {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for b in path_key(archive, cfg!(windows)) {
            h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
        }
        self.dir.join(format!("{h:016x}.run"))
    }

    pub fn find(&self, archive: &Path) -> Option<PathBuf> {
        let text = std::fs::read_to_string(self.record_file(archive)).ok()?;
        let mut lines = text.lines();
        let (path, out) = (lines.next()?, lines.next()?);
        let same = path_key(Path::new(path), cfg!(windows)) == path_key(archive, cfg!(windows));
        (same && !out.is_empty()).then(|| PathBuf::from(out))
    }

    pub fn start(&self, archive: &Path, out: &Path) -> std::io::Result<()> {
        let (Some(a), Some(o)) = (archive.to_str(), out.to_str()) else {
            return Err(std::io::Error::other("non-Unicode path"));
        };
        if a.contains('\n') || o.contains('\n') {
            return Err(std::io::Error::other("path contains line break"));
        }
        std::fs::create_dir_all(&self.dir)?;
        std::fs::write(self.record_file(archive), format!("{a}\n{o}\n"))
    }

    pub fn end(&self, archive: &Path) {
        if !has_progress_file(archive) {
            let _ = std::fs::remove_file(self.record_file(archive));
        }
    }
}

fn archive_base_name(archive: &Path) -> String {
    let raw = archive
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("extracted");
    let lower = raw.to_ascii_lowercase();
    for suffix in [".tar.gz", ".tar.xz", ".tar.zst", ".tgz", ".zip", ".7z", ".rar", ".tar"] {
        if lower.ends_with(suffix) && raw.len() > suffix.len() {
            return raw[..raw.len() - suffix.len()].trim().to_string();
        }
    }
    archive
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("extracted")
        .trim()
        .to_string()
}

fn unique_folder(parent: &Path, base: &str) -> PathBuf {
    let clean = if base.is_empty() { "extracted" } else { base };
    let candidate = parent.join(clean);
    if std::fs::symlink_metadata(&candidate).is_err() {
        return candidate;
    }
    for n in 2..=999 {
        let numbered = parent.join(format!("{clean} ({n})"));
        if std::fs::symlink_metadata(&numbered).is_err() {
            return numbered;
        }
    }
    parent.join(format!("{clean}-{}", uuid::Uuid::new_v4()))
}

/// Extracts `archive` in place using HatchZip CLI (`hatchzip extract --output=... -y -q -- <archive>`).
/// Returns the final folder containing extracted files.
pub fn extract_with_hatchzip(
    tool: &Path,
    archive: &Path,
    password: Option<&str>,
    runs_dir: &Path,
) -> Result<PathBuf> {
    if !archive.is_file() {
        return Err(DebridError::NotFound(format!(
            "Archive not found: {}",
            archive.display()
        )));
    }
    let parent = archive
        .parent()
        .ok_or_else(|| DebridError::Other("Invalid archive directory".into()))?;
    let base = archive_base_name(archive);
    let runs = HatchRuns::new(runs_dir.to_path_buf());

    let work_dir = if let Some(existing) = runs.find(archive) {
        existing
    } else {
        if has_progress_file(archive) {
            return Err(DebridError::Other(
                "Found an existing .hatchzip progress file not created by DebridRelay; skipping to avoid corrupting it.".into(),
            ));
        }
        let w = unique_folder(parent, &format!("{base}.hatchzip-out"));
        runs.start(archive, &w)?;
        w
    };

    std::fs::create_dir_all(&work_dir)?;
    let full = |p: &Path| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let (abs_out, abs_archive) = (full(&work_dir), full(archive));

    let mut output_arg = OsString::from("--output=");
    output_arg.push(&abs_out);

    let mut cmd = Command::new(tool);
    cmd.arg("extract")
        .arg(output_arg)
        .args(["-y", "-q", "--"])
        .arg(&abs_archive)
        .current_dir(&abs_out);
    cmd.env_remove("HATCHZIP_PASSWORD");
    if let Some(pw) = password.filter(|s| !s.is_empty()) {
        cmd.env("HATCHZIP_PASSWORD", pw);
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }

    let output = cmd.output().map_err(|e| {
        DebridError::Other(format!(
            "Failed to launch HatchZip ({}): {e}",
            tool.display()
        ))
    })?;

    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let first_err = stderr
        .lines()
        .map(|l| l.trim().trim_start_matches("error:").trim())
        .find(|l| !l.is_empty())
        .unwrap_or("HatchZip extraction failed")
        .to_string();

    runs.end(archive);

    match output.status.code() {
        Some(0) => {
            let final_dir = unique_folder(parent, &base);
            match std::fs::rename(&work_dir, &final_dir) {
                Ok(()) => Ok(final_dir),
                Err(_) => Ok(work_dir),
            }
        }
        Some(5) => Err(DebridError::Other(if password.is_some() {
            "Wrong archive password".into()
        } else {
            "Archive requires a password".into()
        })),
        Some(3) => Err(DebridError::Other(format!(
            "Not enough free space to extract in place (nothing changed): {first_err}"
        ))),
        Some(130) => Err(DebridError::Other(
            "Extraction paused (progress saved)".into(),
        )),
        Some(4) => Err(DebridError::Other(format!(
            "Archive is damaged (nothing deleted): {first_err}"
        ))),
        _ => {
            if is_not_in_place_error(&stderr) {
                Err(DebridError::Other(
                    "This archive (e.g. solid RAR) cannot be extracted in place without extra free space (--keep-archive).".into(),
                ))
            } else {
                Err(DebridError::Other(format!(
                    "Extraction failed (progress saved if any): {first_err}"
                )))
            }
        }
    }
}

/// Standard pure-Rust `.zip` extraction (used ONLY when the user explicitly turns OFF HatchZip
/// in-place mode). Rejects `.rar`/`.7z`/`.tar` with a note to enable HatchZip.
pub fn extract_zip_standard(archive: &Path) -> Result<PathBuf> {
    if !archive.is_file() {
        return Err(DebridError::NotFound(format!(
            "Archive not found: {}",
            archive.display()
        )));
    }
    let lower = archive
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !lower.ends_with(".zip") {
        let msg = if cfg!(target_os = "android") {
            "Only .zip extraction is built in on Android. Use an Android archive app (e.g. ZArchiver) for .rar, .7z, or .tar."
        } else {
            "Only .zip is supported without HatchZip. Install HatchZip (hatchzip.dev) for .rar, .7z, .tar, and low-space in-place extraction."
        };
        return Err(DebridError::Other(msg.into()));
    }
    let parent = archive
        .parent()
        .ok_or_else(|| DebridError::Other("Invalid archive directory".into()))?;
    let out_dir = unique_folder(parent, &archive_base_name(archive));
    let file = File::open(archive)?;
    let mut zip = zip::ZipArchive::new(file)
        .map_err(|e| DebridError::Other(format!("Invalid ZIP archive: {e}")))?;

    std::fs::create_dir_all(&out_dir)?;
    for i in 0..zip.len() {
        let mut entry = zip
            .by_index(i)
            .map_err(|e| DebridError::Other(format!("ZIP read error: {e}")))?;
        let Some(rel) = entry.enclosed_name().map(|p| p.to_path_buf()) else {
            continue;
        };
        let target = out_dir.join(rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&target)?;
        } else {
            if let Some(p) = target.parent() {
                std::fs::create_dir_all(p)?;
            }
            let mut out = File::create(&target)?;
            std::io::copy(&mut entry, &mut out)?;
        }
    }
    Ok(out_dir)
}

/// Minimal pure-Rust streaming FIPS 180-4 SHA-1 implementation (for `.sha1` sidecar verification).
struct StreamingSha1 {
    state: [u32; 5],
    block: [u8; 64],
    block_len: usize,
    total_bits: u64,
}

impl StreamingSha1 {
    fn new() -> Self {
        Self {
            state: [
                0x6745_2301,
                0xEFCD_AB89,
                0x98BA_DCFE,
                0x1032_5476,
                0xC3D2_E1F0,
            ],
            block: [0u8; 64],
            block_len: 0,
            total_bits: 0,
        }
    }

    fn compress(state: &mut [u32; 5], chunk: &[u8; 64]) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = *state;
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC_u32),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_bits = self.total_bits.wrapping_add((data.len() as u64).wrapping_mul(8));
        if self.block_len > 0 {
            let take = (64 - self.block_len).min(data.len());
            self.block[self.block_len..self.block_len + take].copy_from_slice(&data[..take]);
            self.block_len += take;
            data = &data[take..];
            if self.block_len == 64 {
                let block = self.block;
                Self::compress(&mut self.state, &block);
                self.block_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            Self::compress(&mut self.state, &block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.block[..data.len()].copy_from_slice(data);
            self.block_len = data.len();
        }
    }

    fn finalize(mut self) -> [u8; 20] {
        self.block[self.block_len] = 0x80;
        self.block_len += 1;
        if self.block_len > 56 {
            self.block[self.block_len..64].fill(0);
            let block = self.block;
            Self::compress(&mut self.state, &block);
            self.block_len = 0;
        }
        self.block[self.block_len..56].fill(0);
        self.block[56..64].copy_from_slice(&self.total_bits.to_be_bytes());
        let block = self.block;
        Self::compress(&mut self.state, &block);
        let mut out = [0u8; 20];
        for (i, word) in self.state.iter().enumerate() {
            out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        out
    }
}

/// Computes SHA-256, SHA-1, or MD5 checksum of a file in streaming 1 MiB chunks.
pub fn compute_file_checksum(
    path: &Path,
    algorithm: &str,
    expected: Option<&str>,
) -> Result<ChecksumResult> {
    if !path.is_file() {
        return Err(DebridError::NotFound(format!(
            "File not found: {}",
            path.display()
        )));
    }
    let algo = algorithm.trim().to_ascii_lowercase();
    let mut file = File::open(path)?;
    let mut buf = vec![0u8; 1024 * 1024];

    let (norm_algo, digest) = match algo.as_str() {
        "sha256" | "sha-256" => {
            let mut hasher = Sha256::new();
            loop {
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
            }
            ("sha256", hex::encode(hasher.finalize()))
        }
        "sha1" | "sha-1" => {
            let mut hasher = StreamingSha1::new();
            loop {
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
            }
            ("sha1", hex::encode(hasher.finalize()))
        }
        "md5" => {
            let mut hasher = Md5::new();
            loop {
                let n = file.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
            }
            ("md5", hex::encode(hasher.finalize()))
        }
        other => {
            return Err(DebridError::InvalidInput(format!(
                "Unsupported checksum algorithm '{other}' (use sha256, sha1, or md5)"
            )));
        }
    };

    let expected_match = expected
        .map(|e| e.trim().to_ascii_lowercase())
        .filter(|e| !e.is_empty())
        .map(|e| e == digest);

    Ok(ChecksumResult {
        algorithm: norm_algo.into(),
        digest,
        expected_match,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hatch_runs_roundtrip_and_archive_detection() {
        assert!(is_supported_archive(Path::new("Game.Part1.RAR")));
        assert!(is_supported_archive(Path::new("backup.tar.gz")));
        assert!(is_supported_archive(Path::new("pack.7z")));
        assert!(!is_supported_archive(Path::new("movie.mkv")));

        let tmp = tempfile::tempdir().unwrap();
        let runs = HatchRuns::new(tmp.path().join("runs"));
        let archive = tmp.path().join("sample.zip");
        let out = tmp.path().join("sample.hatchzip-out");
        assert_eq!(runs.find(&archive), None);
        runs.start(&archive, &out).unwrap();
        assert_eq!(runs.find(&archive), Some(out));
        runs.end(&archive);
        assert_eq!(runs.find(&archive), None);
    }

    #[test]
    fn checksum_sha256_and_md5_match() {
        let tmp = tempfile::tempdir().unwrap();
        let p = tmp.path().join("hello.txt");
        std::fs::write(&p, b"hello").unwrap();

        let sha = compute_file_checksum(
            &p,
            "sha256",
            Some("2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"),
        )
        .unwrap();
        assert_eq!(sha.expected_match, Some(true));

        let md = compute_file_checksum(&p, "md5", Some("5d41402abc4b2a76b9719d911017c592")).unwrap();
        assert_eq!(md.expected_match, Some(true));

        let sha1 = compute_file_checksum(&p, "sha1", Some("aaf4c61ddcc5e8a2dabede0f3b482cd9aea9434d")).unwrap();
        assert_eq!(sha1.expected_match, Some(true));
        assert_eq!(sha1.algorithm, "sha1");

        let bad = compute_file_checksum(&p, "md5", Some("0000")).unwrap();
        assert_eq!(bad.expected_match, Some(false));
    }
}
