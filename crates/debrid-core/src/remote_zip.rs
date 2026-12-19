//! Clean-room remote ZIP / ZIP64 browser & direct single-file extractor over HTTP byte-ranges.
//!
//! Fetches only the ZIP End-of-Central-Directory (<= 64 KiB) and the Central Directory table
//! (2 tiny HTTP Range requests even on a 50 GB archive), then streams and decompresses only the
//! chosen entry straight to disk — zero full-archive download and zero local extraction step.

use std::fs::File;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

use flate2::write::DeflateDecoder;
use futures_util::StreamExt;
use reqwest::header::{ACCEPT_ENCODING, CONTENT_RANGE, RANGE};
use reqwest::{Client, StatusCode};

use crate::error::{DebridError, Result};
use crate::models::{RemoteZipEntry, RemoteZipListing};

const EOCD_SIG: u32 = 0x0605_4b50;
const ZIP64_LOCATOR_SIG: u32 = 0x0706_4b50;
const ZIP64_EOCD_SIG: u32 = 0x0606_4b50;
const CD_HEADER_SIG: u32 = 0x0201_4b50;
const LOCAL_HEADER_SIG: u32 = 0x0403_4b50;
const MAX_CD_BYTES: u64 = 32 * 1024 * 1024;
const TAIL_FETCH_BYTES: u64 = 65_536 + 22;

fn le_u16(b: &[u8], off: usize) -> Result<u16> {
    let s = b
        .get(off..off + 2)
        .ok_or_else(|| DebridError::Other("Truncated ZIP structure".into()))?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn le_u32(b: &[u8], off: usize) -> Result<u32> {
    let s = b
        .get(off..off + 4)
        .ok_or_else(|| DebridError::Other("Truncated ZIP structure".into()))?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn le_u64(b: &[u8], off: usize) -> Result<u64> {
    let s = b
        .get(off..off + 8)
        .ok_or_else(|| DebridError::Other("Truncated ZIP structure".into()))?;
    Ok(u64::from_le_bytes([
        s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7],
    ]))
}

fn parse_content_range_total(header: &str) -> Option<u64> {
    let total = header.rsplit('/').next()?.trim();
    if total == "*" {
        return None;
    }
    total.parse::<u64>().ok()
}

async fn fetch_range(client: &Client, url: &str, start: u64, end_inclusive: u64) -> Result<Vec<u8>> {
    let resp = client
        .get(url)
        .header(RANGE, format!("bytes={start}-{end_inclusive}"))
        .header(ACCEPT_ENCODING, "identity")
        .send()
        .await?;
    let status = resp.status();
    if status != StatusCode::PARTIAL_CONTENT {
        return Err(DebridError::Other(format!(
            "Server does not support byte-range ZIP inspection (HTTP {})",
            status.as_u16()
        )));
    }
    Ok(resp.bytes().await?.to_vec())
}

async fn probe_archive_size(client: &Client, url: &str) -> Result<u64> {
    let resp = client
        .get(url)
        .header(RANGE, "bytes=0-0")
        .header(ACCEPT_ENCODING, "identity")
        .send()
        .await?;
    if resp.status() == StatusCode::PARTIAL_CONTENT {
        if let Some(total) = resp
            .headers()
            .get(CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(parse_content_range_total)
        {
            if total >= 22 {
                return Ok(total);
            }
        }
    } else if !resp.status().is_success() {
        return Err(DebridError::Other(format!(
            "Remote archive returned HTTP {}",
            resp.status().as_u16()
        )));
    }
    Err(DebridError::Other(
        "This link does not support HTTP byte-range requests required to inspect ZIP contents remotely.".into(),
    ))
}

fn find_eocd(tail: &[u8]) -> Option<usize> {
    if tail.len() < 22 {
        return None;
    }
    let mut i = tail.len() - 22;
    loop {
        if u32::from_le_bytes([tail[i], tail[i + 1], tail[i + 2], tail[i + 3]]) == EOCD_SIG {
            let comment_len = u16::from_le_bytes([tail[i + 20], tail[i + 21]]) as usize;
            if i + 22 + comment_len == tail.len() {
                return Some(i);
            }
        }
        if i == 0 {
            break;
        }
        i -= 1;
    }
    None
}

/// Sanitizes an archive member path to prevent zip-slip directory traversal.
pub fn sanitize_entry_rel_path(name: &str) -> Option<PathBuf> {
    let normalized = name.replace('\\', "/");
    let mut out = PathBuf::new();
    for comp in Path::new(&normalized).components() {
        if let Component::Normal(seg) = comp {
            let s = seg.to_string_lossy();
            let clean: String = s
                .chars()
                .map(|c| match c {
                    '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\0'..='\x1f' => '_',
                    _ => c,
                })
                .collect();
            let clean = clean.trim().trim_end_matches('.');
            if !clean.is_empty() {
                out.push(clean);
            }
        }
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

/// Reads the ZIP/ZIP64 Central Directory from `url` using minimal HTTP Range requests.
pub async fn list_entries(client: &Client, url: &str) -> Result<RemoteZipListing> {
    let archive_size = probe_archive_size(client, url).await?;
    let tail_start = archive_size.saturating_sub(TAIL_FETCH_BYTES);
    let tail = fetch_range(client, url, tail_start, archive_size - 1).await?;

    let eocd_pos = find_eocd(&tail).ok_or_else(|| {
        DebridError::Other("Could not find a valid ZIP End-of-Central-Directory header.".into())
    })?;

    let mut cd_size = le_u32(&tail, eocd_pos + 12)? as u64;
    let mut cd_offset = le_u32(&tail, eocd_pos + 16)? as u64;

    // ZIP64 extension when values saturate 32/16-bit fields
    if (cd_size == 0xFFFF_FFFF || cd_offset == 0xFFFF_FFFF || le_u16(&tail, eocd_pos + 10)? == 0xFFFF)
        && eocd_pos >= 20
        && le_u32(&tail, eocd_pos - 20)? == ZIP64_LOCATOR_SIG
    {
        let z64_off = le_u64(&tail, eocd_pos - 12)?;
        let z64_buf = if z64_off >= tail_start && (z64_off - tail_start) as usize + 56 <= tail.len()
        {
            let rel = (z64_off - tail_start) as usize;
            tail[rel..rel + 56].to_vec()
        } else {
            fetch_range(client, url, z64_off, z64_off + 55).await?
        };
        if le_u32(&z64_buf, 0)? == ZIP64_EOCD_SIG {
            cd_size = le_u64(&z64_buf, 40)?;
            cd_offset = le_u64(&z64_buf, 48)?;
        }
    }

    if cd_size == 0 || cd_size > MAX_CD_BYTES || cd_offset.saturating_add(cd_size) > archive_size {
        return Err(DebridError::Other(
            "ZIP Central Directory is invalid or too large to inspect remotely.".into(),
        ));
    }

    let cd_buf = if cd_offset >= tail_start
        && (cd_offset - tail_start) as usize + cd_size as usize <= tail.len()
    {
        let rel = (cd_offset - tail_start) as usize;
        tail[rel..rel + cd_size as usize].to_vec()
    } else {
        fetch_range(client, url, cd_offset, cd_offset + cd_size - 1).await?
    };

    let entries = parse_central_directory(&cd_buf)?;
    let total_uncompressed: u64 = entries.iter().map(|e| e.uncompressed_size).sum();

    Ok(RemoteZipListing {
        url: url.to_string(),
        archive_size,
        total_uncompressed,
        entries,
    })
}

fn parse_central_directory(cd: &[u8]) -> Result<Vec<RemoteZipEntry>> {
    let mut entries = Vec::new();
    let mut pos = 0usize;

    while pos + 46 <= cd.len() {
        if le_u32(cd, pos)? != CD_HEADER_SIG {
            break;
        }
        let flags = le_u16(cd, pos + 8)?;
        let method = le_u16(cd, pos + 10)?;
        let crc32 = le_u32(cd, pos + 16)?;
        let mut comp_size = le_u32(cd, pos + 20)? as u64;
        let mut uncomp_size = le_u32(cd, pos + 24)? as u64;
        let name_len = le_u16(cd, pos + 28)? as usize;
        let extra_len = le_u16(cd, pos + 30)? as usize;
        let comment_len = le_u16(cd, pos + 32)? as usize;
        let mut local_off = le_u32(cd, pos + 42)? as u64;

        let name_start = pos + 46;
        let extra_start = name_start + name_len;
        let next_pos = extra_start + extra_len + comment_len;
        if next_pos > cd.len() {
            break;
        }

        let name = String::from_utf8_lossy(&cd[name_start..extra_start]).to_string();

        // Parse ZIP64 extra field (0x0001) if any 32-bit field overflowed
        if uncomp_size == 0xFFFF_FFFF || comp_size == 0xFFFF_FFFF || local_off == 0xFFFF_FFFF {
            let mut ep = extra_start;
            while ep + 4 <= extra_start + extra_len {
                let tag = le_u16(cd, ep)?;
                let sz = le_u16(cd, ep + 2)? as usize;
                let data_start = ep + 4;
                if data_start + sz > extra_start + extra_len {
                    break;
                }
                if tag == 0x0001 {
                    let mut p = data_start;
                    if uncomp_size == 0xFFFF_FFFF && p + 8 <= data_start + sz {
                        uncomp_size = le_u64(cd, p)?;
                        p += 8;
                    }
                    if comp_size == 0xFFFF_FFFF && p + 8 <= data_start + sz {
                        comp_size = le_u64(cd, p)?;
                        p += 8;
                    }
                    if local_off == 0xFFFF_FFFF && p + 8 <= data_start + sz {
                        local_off = le_u64(cd, p)?;
                    }
                    break;
                }
                ep = data_start + sz;
            }
        }

        pos = next_pos;

        // Skip directories
        if name.ends_with('/') || name.ends_with('\\') {
            continue;
        }
        let short_name = name
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(&name)
            .to_string();

        entries.push(RemoteZipEntry {
            name,
            short_name,
            compressed_size: comp_size,
            uncompressed_size: uncomp_size,
            compression_method: method,
            local_header_offset: local_off,
            crc32,
            is_encrypted: (flags & 0x1) != 0,
            supported: (flags & 0x1) == 0 && (method == 0 || method == 8),
        });
    }

    Ok(entries)
}

/// Streams and extracts a single `entry` from a remote ZIP URL directly into `dest_dir`.
pub async fn download_entry<F>(
    client: &Client,
    url: &str,
    entry: &RemoteZipEntry,
    dest_dir: &Path,
    preserve_subdirs: bool,
    on_progress: F,
) -> Result<PathBuf>
where
    F: Fn(u64, u64) + Send + Sync,
{
    if entry.is_encrypted {
        return Err(DebridError::Unsupported(format!(
            "'{}' is password-encrypted and cannot be extracted remotely.",
            entry.short_name
        )));
    }
    if entry.compression_method != 0 && entry.compression_method != 8 {
        return Err(DebridError::Unsupported(format!(
            "'{}' uses unsupported ZIP compression method {} (only Store and Deflate are supported).",
            entry.short_name, entry.compression_method
        )));
    }

    let rel = sanitize_entry_rel_path(&entry.name)
        .ok_or_else(|| DebridError::InvalidInput("Invalid archive entry name".into()))?;
    let final_path = if preserve_subdirs {
        dest_dir.join(&rel)
    } else {
        let leaf = rel
            .file_name()
            .ok_or_else(|| DebridError::InvalidInput("Invalid archive file name".into()))?;
        dest_dir.join(leaf)
    };
    if let Some(parent) = final_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    // Read 30-byte Local File Header to get exact compressed payload offset
    let lfh = fetch_range(
        client,
        url,
        entry.local_header_offset,
        entry.local_header_offset + 29,
    )
    .await?;
    if le_u32(&lfh, 0)? != LOCAL_HEADER_SIG {
        return Err(DebridError::Other(
            "Invalid ZIP local file header at entry offset.".into(),
        ));
    }
    let lfh_name_len = le_u16(&lfh, 26)? as u64;
    let lfh_extra_len = le_u16(&lfh, 28)? as u64;
    let data_start = entry.local_header_offset + 30 + lfh_name_len + lfh_extra_len;

    let part_path = final_path.with_extension(format!(
        "{}debridzip",
        final_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!("{e}."))
            .unwrap_or_default()
    ));

    let out_file = File::create(&part_path)?;
    let mut written_in = 0u64;
    let total_in = entry.compressed_size;

    if total_in == 0 {
        drop(out_file);
        let _ = std::fs::remove_file(&final_path);
        std::fs::rename(&part_path, &final_path)?;
        on_progress(0, 0);
        return Ok(final_path);
    }

    let resp = client
        .get(url)
        .header(RANGE, format!("bytes={data_start}-{}", data_start + total_in - 1))
        .header(ACCEPT_ENCODING, "identity")
        .send()
        .await?;
    if resp.status() != StatusCode::PARTIAL_CONTENT {
        let _ = std::fs::remove_file(&part_path);
        return Err(DebridError::Other(format!(
            "Remote ZIP stream rejected range request (HTTP {})",
            resp.status().as_u16()
        )));
    }

    let mut stream = resp.bytes_stream();
    let mut last_emit = std::time::Instant::now()
        .checked_sub(std::time::Duration::from_secs(1))
        .unwrap_or_else(std::time::Instant::now);

    if entry.compression_method == 0 {
        let mut f = out_file;
        while let Some(chunk) = stream.next().await {
            let bytes = chunk?;
            f.write_all(&bytes)?;
            written_in = written_in.saturating_add(bytes.len() as u64);
            if last_emit.elapsed() >= std::time::Duration::from_millis(150) {
                last_emit = std::time::Instant::now();
                on_progress(written_in, total_in);
            }
        }
        f.sync_all()?;
    } else {
        let mut decoder = DeflateDecoder::new(out_file);
        while let Some(chunk) = stream.next().await {
            let bytes = chunk?;
            decoder.write_all(&bytes)?;
            written_in = written_in.saturating_add(bytes.len() as u64);
            if last_emit.elapsed() >= std::time::Duration::from_millis(150) {
                last_emit = std::time::Instant::now();
                on_progress(written_in, total_in);
            }
        }
        let f = decoder.finish()?;
        f.sync_all()?;
    }

    if final_path.exists() {
        let _ = std::fs::remove_file(&final_path);
    }
    std::fs::rename(&part_path, &final_path)?;
    on_progress(total_in, total_in);
    Ok(final_path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn sanitizes_zip_slip_paths() {
        assert_eq!(
            sanitize_entry_rel_path("../../evil/../../movie.mkv").unwrap(),
            PathBuf::from("evil/movie.mkv")
        );
        assert!(sanitize_entry_rel_path("../../../").is_none());
    }

    #[test]
    fn parses_real_zip_central_directory() {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut buf);
            let opts = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zw.start_file("Show/ep01.mkv", opts).unwrap();
            zw.write_all(b"hello world from remote zip!").unwrap();
            zw.finish().unwrap();
        }
        let data = buf.into_inner();
        let eocd = find_eocd(&data).unwrap();
        let cd_size = le_u32(&data, eocd + 12).unwrap() as usize;
        let cd_off = le_u32(&data, eocd + 16).unwrap() as usize;
        let entries = parse_central_directory(&data[cd_off..cd_off + cd_size]).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].short_name, "ep01.mkv");
        assert_eq!(entries[0].uncompressed_size, 28);
        assert!(entries[0].supported);
    }
}
