//! Sidecar checksum manifest discovery & parsing (`.md5`, `.sha256`, `.sha1`).
//!
//! Supports GNU coreutils (`<hash>  path`, `<hash> *path`), QuickSFV
//! (`<hash> *../fg-01.bin`, `;` comments, Windows backslashes), and BSD tag
//! formats (`MD5 (file) = <hash>`, `SHA256 (file) = <hash>`, `SHA1 (file) = <hash>`).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// Maximum sidecar checksum file size we will read from disk or fetch from cloud (1 MiB).
pub const MAX_SIDECAR_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredChecksum {
    pub algorithm: &'static str,
    pub hash: String,
    pub source_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestEntry {
    pub path: String,
    pub algorithm: &'static str,
    pub hash: String,
}

/// Identifies supported sidecar checksum manifest filenames and returns their expected algorithm.
pub fn sidecar_algorithm_for_filename(name: &str) -> Option<&'static str> {
    let base = name
        .trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if base.is_empty() {
        return None;
    }
    if let Some((_, ext)) = base.rsplit_once('.') {
        match ext {
            "md5" | "md5sum" | "md5sums" => return Some("md5"),
            "sha256" | "sha256sum" | "sha256sums" => return Some("sha256"),
            "sha1" | "sha1sum" | "sha1sums" => return Some("sha1"),
            "txt" => {
                if base.contains("md5sum") || base == "md5.txt" {
                    return Some("md5");
                }
                if base.contains("sha256") {
                    return Some("sha256");
                }
                if base.contains("sha1") {
                    return Some("sha1");
                }
            }
            _ => {}
        }
    } else {
        if base == "md5sums" || base == "md5sum" {
            return Some("md5");
        }
        if base == "sha256sums" || base == "sha256sum" {
            return Some("sha256");
        }
        if base == "sha1sums" || base == "sha1sum" {
            return Some("sha1");
        }
    }
    None
}

pub fn algo_priority(algo: &str) -> u8 {
    match algo {
        "md5" => 0,
        "sha256" => 1,
        "sha1" => 2,
        _ => 3,
    }
}

fn algo_from_hex_len(token: &str) -> Option<&'static str> {
    if !token.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match token.len() {
        32 => Some("md5"),
        40 => Some("sha1"),
        64 => Some("sha256"),
        _ => None,
    }
}

/// Parses `.md5`, `.sha256`, and `.sha1` manifest text into structured `(path, algo, hash)` entries.
pub fn parse_checksum_manifest(content: &str, expected_algo: Option<&str>) -> Vec<ManifestEntry> {
    let mut entries = Vec::new();
    let body = content.strip_prefix('\u{feff}').unwrap_or(content);

    for raw_line in body.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }

        // 1. BSD tagged format: `MD5 (path/to/file) = <hex>` / `SHA256 (file) = <hex>`
        if let Some((lhs, rhs)) = line.rsplit_once('=') {
            let candidate_hash = rhs.trim();
            if let Some(detected) = algo_from_hex_len(candidate_hash) {
                if let (Some(open_idx), Some(close_idx)) = (lhs.find('('), lhs.rfind(')')) {
                    if close_idx > open_idx + 1 {
                        let tag = lhs[..open_idx].trim().to_ascii_lowercase();
                        let tag_matches = match detected {
                            "md5" => tag == "md5",
                            "sha1" => tag == "sha1" || tag == "sha-1",
                            "sha256" => tag == "sha256" || tag == "sha-256",
                            _ => false,
                        };
                        if tag_matches && expected_algo.is_none_or(|e| e == detected) {
                            let target = lhs[open_idx + 1..close_idx].trim();
                            if !target.is_empty() {
                                entries.push(ManifestEntry {
                                    path: target.to_string(),
                                    algorithm: detected,
                                    hash: candidate_hash.to_ascii_lowercase(),
                                });
                                continue;
                            }
                        }
                    }
                }
            }
        }

        // 2. GNU coreutils / QuickSFV format: `<hex> *../fg-01.bin` or `<hex>  fg-01.bin`
        let split_pos = line.find(|c: char| c.is_ascii_whitespace());
        let Some(ws_idx) = split_pos else {
            continue;
        };
        let hash_tok = &line[..ws_idx];
        let Some(detected) = algo_from_hex_len(hash_tok) else {
            continue;
        };
        if expected_algo.is_some_and(|e| e != detected) {
            continue;
        }

        let rest = line[ws_idx..].trim_start();
        let target = rest.strip_prefix('*').unwrap_or(rest).trim();
        if target.is_empty() {
            continue;
        }
        entries.push(ManifestEntry {
            path: target.to_string(),
            algorithm: detected,
            hash: hash_tok.to_ascii_lowercase(),
        });
    }

    entries
}

/// Lexically joins a base directory string and a relative entry path (resolving `.` and `..`),
/// returning a lowercase forward-slash path for case-insensitive comparison.
fn lexical_join_norm(base_dir: Option<&str>, rel_path: &str) -> String {
    let mut stack: Vec<String> = Vec::new();
    let combined = match base_dir.map(str::trim).filter(|s| !s.is_empty()) {
        Some(base) => format!("{base}/{rel_path}"),
        None => rel_path.to_string(),
    };
    for part in combined.split(['/', '\\']) {
        let seg = part.trim();
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            // Never pop a Windows drive prefix like "e:"
            if stack.len() > 1
                || (stack.len() == 1 && !stack[0].ends_with(':'))
            {
                stack.pop();
            }
            continue;
        }
        stack.push(seg.to_ascii_lowercase());
    }
    stack.join("/")
}

fn normalize_path_key(raw: &str) -> String {
    lexical_join_norm(None, raw)
}

fn basename_lower(raw: &str) -> String {
    raw.trim()
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
}

/// Looks up the expected checksum for a downloaded file inside parsed manifest entries.
///
/// Prefers an exact lexically-resolved path match (e.g. `MD5/` + `../fg-01.bin` -> `fg-01.bin`),
/// then falls back to an exact filename match (handling flattened legacy downloads).
pub fn lookup_entry_in_manifest(
    entries: &[ManifestEntry],
    sidecar_dir: Option<&str>,
    target_full_paths: &[String],
    target_filename: &str,
) -> Option<(&'static str, String)> {
    let norm_targets: Vec<String> = target_full_paths
        .iter()
        .map(|p| normalize_path_key(p))
        .filter(|p| !p.is_empty())
        .collect();
    let target_base = basename_lower(target_filename);
    if target_base.is_empty() {
        return None;
    }

    // Pass 1: exact lexical path match (full path or suffix path match)
    let mut exact_matches: Vec<(&'static str, String)> = Vec::new();
    for entry in entries {
        let resolved = lexical_join_norm(sidecar_dir, &entry.path);
        if resolved.is_empty() {
            continue;
        }
        let matched = norm_targets.iter().any(|t| {
            t == &resolved
                || t.ends_with(&format!("/{resolved}"))
                || resolved.ends_with(&format!("/{t}"))
        });
        if matched {
            exact_matches.push((entry.algorithm, entry.hash.clone()));
        }
    }
    if !exact_matches.is_empty() {
        exact_matches.sort_by_key(|(algo, _)| algo_priority(algo));
        return exact_matches.into_iter().next();
    }

    // Pass 2: unique basename match (handles flattened legacy paths or moved manifests)
    let mut base_matches: Vec<(&'static str, String)> = entries
        .iter()
        .filter(|e| basename_lower(&e.path) == target_base)
        .map(|e| (e.algorithm, e.hash.clone()))
        .collect();
    if !base_matches.is_empty() {
        base_matches.sort_by_key(|(algo, _)| algo_priority(algo));
        return base_matches.into_iter().next();
    }

    None
}

fn is_checksum_subfolder_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "md5" | "md5s" | "checksum" | "checksums" | "sha256" | "sha1" | "hash" | "hashes" | "sfv"
    )
}

/// Scans `file_path`'s parent directory, `save_dir`, and common checksum subfolders (like `MD5/`)
/// for local `.md5` / `.sha256` / `.sha1` files (< 1 MiB) and resolves an expected checksum for
/// `file_path`. Prefers `.md5` over `.sha256` over `.sha1`.
pub fn discover_local_sidecar_checksum(
    file_path: &Path,
    save_dir: &Path,
) -> Option<DiscoveredChecksum> {
    let target_name = file_path.file_name()?.to_str()?.to_string();
    let target_self_key = normalize_path_key(&file_path.to_string_lossy());

    let mut dirs_to_scan: Vec<PathBuf> = Vec::new();
    let mut seen_dirs: HashSet<String> = HashSet::new();
    fn push_dir(p: PathBuf, dirs: &mut Vec<PathBuf>, seen: &mut HashSet<String>) {
        if !p.is_dir() {
            return;
        }
        let k = normalize_path_key(&p.to_string_lossy());
        if !k.is_empty() && seen.insert(k) {
            dirs.push(p);
        }
    }

    let parent = file_path.parent().map(Path::to_path_buf);
    if let Some(ref p) = parent {
        push_dir(p.clone(), &mut dirs_to_scan, &mut seen_dirs);
    }
    if !save_dir.as_os_str().is_empty() {
        push_dir(save_dir.to_path_buf(), &mut dirs_to_scan, &mut seen_dirs);
    }

    // Add common checksum subfolders (e.g. `MD5/`, `checksums/`, `SHA256/`) under parent & save_dir
    let base_roots: Vec<PathBuf> = dirs_to_scan.clone();
    for root in base_roots {
        if let Ok(read_dir) = std::fs::read_dir(&root) {
            for entry in read_dir.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                        if is_checksum_subfolder_name(name) {
                            push_dir(p, &mut dirs_to_scan, &mut seen_dirs);
                        }
                    }
                }
            }
        }
    }

    // Also inspect 1 level up if `file_path` sits in a nested subfolder under `save_dir`
    if let Some(ref p) = parent {
        if let Some(gp) = p.parent() {
            if save_dir.as_os_str().is_empty() || gp.starts_with(save_dir) {
                push_dir(gp.to_path_buf(), &mut dirs_to_scan, &mut seen_dirs);
            }
        }
    }

    // Gather candidate manifest files (<= 1 MiB) sorted by algorithm preference (MD5 -> SHA256 -> SHA1)
    let mut candidates: Vec<(u8, &'static str, PathBuf)> = Vec::new();
    let mut seen_files: HashSet<String> = HashSet::new();
    for dir in dirs_to_scan {
        let Ok(read_dir) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in read_dir.flatten() {
            let p = entry.path();
            if !p.is_file() {
                continue;
            }
            let key = normalize_path_key(&p.to_string_lossy());
            if key.is_empty() || key == target_self_key || !seen_files.insert(key) {
                continue;
            }
            let Some(fname) = p.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(algo) = sidecar_algorithm_for_filename(fname) else {
                continue;
            };
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.len() == 0 || meta.len() > MAX_SIDECAR_BYTES {
                continue;
            }
            candidates.push((algo_priority(algo), algo, p));
        }
    }

    candidates.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.cmp(&b.2)));

    let mut target_paths = vec![file_path.to_string_lossy().to_string()];
    if let Ok(rel) = file_path.strip_prefix(save_dir) {
        let rel_str = rel.to_string_lossy().to_string();
        if !rel_str.is_empty() {
            target_paths.push(rel_str);
        }
    }

    for (_, expected_algo, manifest_path) in candidates {
        let Ok(bytes) = std::fs::read(&manifest_path) else {
            continue;
        };
        let text = String::from_utf8_lossy(&bytes);
        let entries = parse_checksum_manifest(&text, Some(expected_algo));
        if entries.is_empty() {
            continue;
        }
        let sidecar_dir = manifest_path
            .parent()
            .map(|p| p.to_string_lossy().to_string());
        if let Some((algo, hash)) =
            lookup_entry_in_manifest(&entries, sidecar_dir.as_deref(), &target_paths, &target_name)
        {
            let source_label = manifest_path
                .strip_prefix(save_dir)
                .ok()
                .map(|r| r.to_string_lossy().replace('\\', "/"))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    manifest_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("sidecar")
                        .to_string()
                });
            return Some(DiscoveredChecksum {
                algorithm: algo,
                hash,
                source_label,
            });
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_quicksfv_gnu_and_bsd_manifests() {
        let sample = "\u{feff}; Generated by QuickSFV v2.36\r\n\
            # comment line\r\n\
            a1b2c3d4e5f60718293a4b5c6d7e8f90 *../fg-01.bin\r\n\
            11223344556677889900aabbccddeeff  Verify BIN files before installation.bat\r\n\
            MD5 (setup.exe) = FFEEDDCCBBAA00998877665544332211\r\n";

        let entries = parse_checksum_manifest(sample, Some("md5"));
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].path, "../fg-01.bin");
        assert_eq!(entries[0].hash, "a1b2c3d4e5f60718293a4b5c6d7e8f90");
        assert_eq!(entries[1].path, "Verify BIN files before installation.bat");
        assert_eq!(entries[2].path, "setup.exe");
        assert_eq!(entries[2].hash, "ffeeddccbbaa00998877665544332211");
    }

    #[test]
    fn discovers_quicksfv_md5_in_md5_subfolder_with_parent_relative_paths() {
        let tmp = tempfile::tempdir().unwrap();
        let pack_dir = tmp.path().join("OpenArchive-Release-Pack");
        let md5_dir = pack_dir.join("MD5");
        std::fs::create_dir_all(&md5_dir).unwrap();

        let fg01 = pack_dir.join("fg-01.bin");
        let setup = pack_dir.join("setup.exe");
        std::fs::write(&fg01, b"dummy").unwrap();
        std::fs::write(&setup, b"dummy").unwrap();

        std::fs::write(
            md5_dir.join("pack-bins.md5"),
            "; QuickSFV\n\
             aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa *../fg-01.bin\n\
             bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb *..\\setup.exe\n",
        )
        .unwrap();

        let d1 = discover_local_sidecar_checksum(&fg01, &pack_dir).unwrap();
        assert_eq!(d1.algorithm, "md5");
        assert_eq!(d1.hash, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
        assert_eq!(d1.source_label, "MD5/pack-bins.md5");

        let d2 = discover_local_sidecar_checksum(&setup, &pack_dir).unwrap();
        assert_eq!(d2.algorithm, "md5");
        assert_eq!(d2.hash, "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
    }

    #[test]
    fn discovers_sha256_and_sha1_sidecars_with_md5_priority() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let iso = dir.join("ubuntu.iso");
        std::fs::write(&iso, b"iso").unwrap();

        let sha1 = "aaf4c61ddcc5e8a2dabede0f3b482cd9aea9434d";
        let sha256 = "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824";
        std::fs::write(dir.join("SHA1SUMS.sha1"), format!("{sha1}  ubuntu.iso\n")).unwrap();

        let d_sha1 = discover_local_sidecar_checksum(&iso, dir).unwrap();
        assert_eq!(d_sha1.algorithm, "sha1");
        assert_eq!(d_sha1.hash, sha1);

        // Adding a .sha256 file takes priority over .sha1
        std::fs::write(dir.join("SHA256SUMS.sha256"), format!("{sha256} *ubuntu.iso\n")).unwrap();
        let d_sha256 = discover_local_sidecar_checksum(&iso, dir).unwrap();
        assert_eq!(d_sha256.algorithm, "sha256");
        assert_eq!(d_sha256.hash, sha256);

        // Adding a .md5 file takes priority over .sha256
        let md5 = "5d41402abc4b2a76b9719d911017c592";
        std::fs::write(dir.join("checksums.md5"), format!("{md5}  ubuntu.iso\n")).unwrap();
        let d_md5 = discover_local_sidecar_checksum(&iso, dir).unwrap();
        assert_eq!(d_md5.algorithm, "md5");
        assert_eq!(d_md5.hash, md5);
    }
}
