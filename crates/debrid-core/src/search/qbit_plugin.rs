use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use regex::Regex;
use reqwest::Client;
use serde::Deserialize;
use tokio::process::Command as TokioCommand;
use uuid::Uuid;

use crate::error::{DebridError, Result};
use crate::models::{
    extract_info_hash, LocalTorznabCandidate, PluginUpdateReport, PythonRuntimeStatus,
    QbitImportCandidate, SearchCategory, SearchPluginInfo, SearchResult,
};
use crate::search::{parse_human_size, SearchProvider};

/// Official qBittorrent upstream search-plugins registry (`versions.txt` + `<name>.py`).
pub const QBIT_OFFICIAL_BASE_URL: &str =
    "https://raw.githubusercontent.com/qbittorrent/search-plugins/master/nova3/engines";

const NOVAPRINTER_PY: &str = r#"import json
import sys


def prettyPrinter(dictionary):
    if not isinstance(dictionary, dict):
        return
    payload = {}
    for k, v in dictionary.items():
        payload[str(k)] = "" if v is None else str(v)
    sys.stdout.write("__DBX_RES__:" + json.dumps(payload, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def anySizeToBytes(size_string):
    try:
        s = str(size_string).strip().replace(",", "")
        if not s or s == "-1":
            return -1
        parts = s.split()
        num = float(parts[0])
        unit = parts[1].lower() if len(parts) > 1 else "b"
        mult = {
            "b": 1,
            "kb": 1024,
            "kib": 1024,
            "mb": 1024 ** 2,
            "mib": 1024 ** 2,
            "gb": 1024 ** 3,
            "gib": 1024 ** 3,
            "tb": 1024 ** 4,
            "tib": 1024 ** 4,
            "pb": 1024 ** 5,
            "pib": 1024 ** 5,
        }.get(unit, 1)
        return int(num * mult)
    except Exception:
        return -1
"#;

const HELPERS_PY: &str = r#"import gzip
import html
import os
import ssl
import tempfile
import urllib.parse
import urllib.request
import zlib

headers = {
    "User-Agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
}


def getBrowserUserAgent():
    return headers["User-Agent"]


def htmlentitydecode(s):
    return html.unescape(s or "")


def _decompress(raw, encoding):
    enc = (encoding or "").lower()
    if "gzip" in enc:
        try:
            return gzip.decompress(raw)
        except Exception:
            return raw
    if "deflate" in enc:
        try:
            return zlib.decompress(raw)
        except Exception:
            try:
                return zlib.decompress(raw, -zlib.MAX_WBITS)
            except Exception:
                return raw
    return raw


def retrieve_url(
    url,
    custom_headers=None,
    request_data=None,
    ssl_context=None,
    unescape_html_entities=True,
):
    req_headers = dict(headers)
    req_headers["Accept-Encoding"] = "gzip, deflate"
    if isinstance(custom_headers, dict):
        req_headers.update(custom_headers)

    data = None
    if request_data is not None:
        if isinstance(request_data, dict):
            data = urllib.parse.urlencode(request_data).encode("utf-8")
        elif isinstance(request_data, str):
            data = request_data.encode("utf-8")
        else:
            data = request_data

    req = urllib.request.Request(url, data=data, headers=req_headers)
    ctx = ssl_context or ssl.create_default_context()
    with urllib.request.urlopen(req, timeout=10, context=ctx) as resp:
        raw = resp.read()
        raw = _decompress(raw, resp.headers.get("Content-Encoding", ""))
        charset = resp.headers.get_content_charset() or "utf-8"
        try:
            text = raw.decode(charset, errors="replace")
        except Exception:
            text = raw.decode("utf-8", errors="replace")
        return html.unescape(text) if unescape_html_entities else text


def retrieve_url_nodecode(url, custom_headers=None, request_data=None, ssl_context=None):
    return retrieve_url(
        url,
        custom_headers=custom_headers,
        request_data=request_data,
        ssl_context=ssl_context,
        unescape_html_entities=False,
    )


def download_file(url, referer=None, ssl_context=None):
    req_headers = dict(headers)
    if referer:
        req_headers["Referer"] = referer
    req = urllib.request.Request(url, headers=req_headers)
    ctx = ssl_context or ssl.create_default_context()
    fd, path = tempfile.mkstemp(suffix=".torrent", prefix="dbx_")
    try:
        with urllib.request.urlopen(req, timeout=12, context=ctx) as resp:
            raw = resp.read()
            raw = _decompress(raw, resp.headers.get("Content-Encoding", ""))
            with os.fdopen(fd, "wb") as f:
                f.write(raw)
        return f"{path} {url}"
    except Exception:
        try:
            os.close(fd)
        except Exception:
            pass
        raise
"#;

const RUNNER_PY: &str = r##"import importlib.util
import inspect
import json
import os
import re
import sys
import urllib.parse

if hasattr(sys.stdout, "reconfigure"):
    sys.stdout.reconfigure(encoding="utf-8", errors="replace")
if hasattr(sys.stderr, "reconfigure"):
    sys.stderr.reconfigure(encoding="utf-8", errors="replace")

RUNTIME_DIR = os.path.dirname(os.path.abspath(__file__))
if RUNTIME_DIR not in sys.path:
    sys.path.insert(0, RUNTIME_DIR)


def _extract_version(src):
    m = re.search(r"#\s*VERSION\s*:\s*([0-9A-Za-z._-]+)", src, re.IGNORECASE)
    return m.group(1).strip() if m else "1.0"


def _load_plugin_class(plugin_path):
    eng_dir = os.path.dirname(os.path.abspath(plugin_path))
    if eng_dir not in sys.path:
        sys.path.insert(1, eng_dir)

    stem = os.path.splitext(os.path.basename(plugin_path))[0]
    spec = importlib.util.spec_from_file_location(f"dbx_plugin_{stem}", plugin_path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"Could not load plugin module from {plugin_path}")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)

    candidates = []
    for _, obj in inspect.getmembers(mod, inspect.isclass):
        if obj.__module__ != mod.__name__:
            continue
        if callable(getattr(obj, "search", None)):
            candidates.append(obj)

    if not candidates:
        raise RuntimeError("No search engine class with a search(what, cat) method found")

    # Prefer class matching filename or defining url & name
    for cls in candidates:
        if hasattr(cls, "url") and hasattr(cls, "name"):
            return cls
    return candidates[0]


def cmd_inspect(plugin_path):
    with open(plugin_path, "r", encoding="utf-8", errors="replace") as f:
        src = f.read()
    version = _extract_version(src)
    cls = _load_plugin_class(plugin_path)
    stem = os.path.splitext(os.path.basename(plugin_path))[0]
    name = str(getattr(cls, "name", "") or stem).strip()
    url = str(getattr(cls, "url", "") or "").strip()
    cats_raw = getattr(cls, "supported_categories", None)
    if isinstance(cats_raw, dict):
        cats = [str(k).lower() for k in cats_raw.keys()]
    elif isinstance(cats_raw, (list, tuple, set)):
        cats = [str(k).lower() for k in cats_raw]
    else:
        cats = ["all"]
    meta = {
        "name": name,
        "version": version,
        "url": url,
        "categories": cats or ["all"],
    }
    sys.stdout.write("__DBX_META__:" + json.dumps(meta, ensure_ascii=False) + "\n")
    sys.stdout.flush()


def cmd_search(plugin_path, cat, query):
    cls = _load_plugin_class(plugin_path)
    engine = cls()
    cats_raw = getattr(engine, "supported_categories", None)
    eff_cat = (cat or "all").lower()
    if isinstance(cats_raw, dict):
        if eff_cat not in cats_raw:
            if "all" in cats_raw:
                eff_cat = "all"
            else:
                return
    encoded = urllib.parse.quote(query, safe="")
    engine.search(encoded, eff_cat)


def main():
    if len(sys.argv) < 3:
        sys.stderr.write("Usage: runner.py --inspect <path> | --search <path> <cat> <query>\n")
        sys.exit(2)
    mode = sys.argv[1]
    plugin_path = sys.argv[2]
    if mode == "--inspect":
        cmd_inspect(plugin_path)
    elif mode == "--search":
        cat = sys.argv[3] if len(sys.argv) > 3 else "all"
        query = sys.argv[4] if len(sys.argv) > 4 else ""
        cmd_search(plugin_path, cat, query)
    else:
        sys.stderr.write(f"Unknown mode: {mode}\n")
        sys.exit(2)


if __name__ == "__main__":
    main()
"##;

#[derive(Debug, Clone)]
pub struct PythonInvocation {
    pub program: String,
    pub prefix_args: Vec<String>,
    pub version: String,
}

#[derive(Debug, Deserialize)]
struct InspectedPluginMeta {
    name: String,
    version: String,
    url: String,
    categories: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RawPluginResult {
    #[serde(default)]
    link: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    size: String,
    #[serde(default)]
    seeds: String,
    #[serde(default)]
    leech: String,
    #[serde(default)]
    engine_url: String,
    #[serde(default)]
    desc_link: String,
    #[serde(default)]
    pub_date: String,
}

fn configure_hidden_std_cmd(cmd: &mut std::process::Command) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

fn configure_hidden_tokio_cmd(cmd: &mut TokioCommand) {
    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000);
    }
    #[cfg(not(windows))]
    let _ = cmd;
}

fn probe_python_candidate(program: &str, prefix_args: &[&str]) -> Option<PythonInvocation> {
    let mut cmd = std::process::Command::new(program);
    configure_hidden_std_cmd(&mut cmd);
    for a in prefix_args {
        cmd.arg(a);
    }
    cmd.arg("--version");
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let combined = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let version_line = combined
        .lines()
        .map(str::trim)
        .find(|line| line.starts_with("Python 3."))?;
    Some(PythonInvocation {
        program: program.to_string(),
        prefix_args: prefix_args.iter().map(|s| (*s).to_string()).collect(),
        version: version_line.to_string(),
    })
}

pub fn find_python_invocation() -> Option<PythonInvocation> {
    #[cfg(target_os = "android")]
    {
        None
    }

    #[cfg(windows)]
    {
        for (prog, args) in [
            ("py", &["-3"][..]),
            ("python3", &[][..]),
            ("python", &[][..]),
        ] {
            if let Some(found) = probe_python_candidate(prog, args) {
                return Some(found);
            }
        }

        // Check standard python.org Windows install directories in case PATH isn't set
        let mut dirs_to_scan: Vec<PathBuf> = Vec::new();
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            dirs_to_scan.push(PathBuf::from(local).join("Programs").join("Python"));
        }
        if let Ok(pf) = std::env::var("ProgramFiles") {
            dirs_to_scan.push(PathBuf::from(pf));
        }
        dirs_to_scan.push(PathBuf::from("C:\\"));

        let mut exe_candidates: Vec<PathBuf> = Vec::new();
        for base in dirs_to_scan {
            if let Ok(entries) = std::fs::read_dir(&base) {
                for entry in entries.flatten() {
                    let fname = entry.file_name().to_string_lossy().to_lowercase();
                    if fname.starts_with("python3") {
                        let py = entry.path().join("python.exe");
                        if py.is_file() {
                            exe_candidates.push(py);
                        }
                    }
                }
            }
        }
        exe_candidates.sort();
        exe_candidates.reverse();
        for py in exe_candidates {
            if let Some(found) = probe_python_candidate(&py.to_string_lossy(), &[]) {
                return Some(found);
            }
        }
        None
    }

    #[cfg(all(not(windows), not(target_os = "android")))]
    {
        for prog in ["python3", "python"] {
            if let Some(found) = probe_python_candidate(prog, &[]) {
                return Some(found);
            }
        }
        None
    }
}

/// Optional embedded Python 3 runner (used on Android via Chaquopy so qBittorrent `.py` plugins
/// work natively with zero external Python installation).
pub trait EmbeddedPythonRunner: Send + Sync {
    fn python_version(&self) -> Option<String>;
    fn inspect_plugin(&self, plugin_path: &Path) -> std::result::Result<String, String>;
    fn run_plugin_search(
        &self,
        plugin_path: &Path,
        query: &str,
        category: &str,
    ) -> std::result::Result<String, String>;
}

static EMBEDDED_PYTHON_RUNNER: OnceLock<Arc<dyn EmbeddedPythonRunner>> = OnceLock::new();

pub fn register_embedded_python_runner(runner: Arc<dyn EmbeddedPythonRunner>) {
    let _ = EMBEDDED_PYTHON_RUNNER.set(runner);
}

#[derive(Debug, Deserialize)]
struct EmbeddedInspectEnvelope {
    ok: bool,
    meta: Option<InspectedPluginMeta>,
}

#[derive(Debug, Deserialize)]
struct EmbeddedSearchEnvelope {
    ok: bool,
    #[serde(default)]
    results: Vec<RawPluginResult>,
    error: Option<String>,
}

pub fn detect_python_runtime() -> PythonRuntimeStatus {
    if let Some(runner) = EMBEDDED_PYTHON_RUNNER.get() {
        let ver = runner.python_version();
        return PythonRuntimeStatus {
            available: ver.is_some(),
            command: Some("embedded-python".into()),
            version: ver,
            supported_platform: true,
        };
    }
    let supported_platform = !cfg!(target_os = "android");
    if !supported_platform {
        return PythonRuntimeStatus {
            available: false,
            command: None,
            version: None,
            supported_platform: false,
        };
    }
    match find_python_invocation() {
        Some(inv) => {
            let cmd = if inv.prefix_args.is_empty() {
                inv.program
            } else {
                format!("{} {}", inv.program, inv.prefix_args.join(" "))
            };
            PythonRuntimeStatus {
                available: true,
                command: Some(cmd),
                version: Some(inv.version),
                supported_platform: true,
            }
        }
        None => PythonRuntimeStatus {
            available: false,
            command: None,
            version: None,
            supported_platform: true,
        },
    }
}

pub fn plugins_root_dir(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join("search_plugins")
}

pub fn engines_dir(app_data_dir: &Path) -> PathBuf {
    plugins_root_dir(app_data_dir).join("engines")
}

fn runtime_dir(app_data_dir: &Path) -> PathBuf {
    plugins_root_dir(app_data_dir).join("runtime")
}

fn manifest_path(app_data_dir: &Path) -> PathBuf {
    plugins_root_dir(app_data_dir).join("plugins.json")
}

pub fn ensure_runtime_files(app_data_dir: &Path) -> Result<PathBuf> {
    let rt = runtime_dir(app_data_dir);
    let eng = engines_dir(app_data_dir);
    std::fs::create_dir_all(&rt)?;
    std::fs::create_dir_all(&eng)?;

    let files = [
        ("novaprinter.py", NOVAPRINTER_PY),
        ("helpers.py", HELPERS_PY),
        ("runner.py", RUNNER_PY),
    ];
    for (name, content) in files {
        let p = rt.join(name);
        let needs_write = std::fs::read_to_string(&p)
            .map(|existing| existing != content)
            .unwrap_or(true);
        if needs_write {
            std::fs::write(&p, content)?;
        }
    }
    Ok(rt.join("runner.py"))
}

pub fn sanitize_plugin_id(raw: &str) -> String {
    let stem = raw
        .trim()
        .trim_end_matches(".py")
        .trim_end_matches(".PY")
        .to_lowercase();
    let cleaned: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = cleaned.trim_matches('_').to_string();
    if trimmed.is_empty() {
        format!("plugin_{}", &Uuid::new_v4().to_string()[..8])
    } else {
        trimmed
    }
}

/// Fast, dependency-free static metadata extraction for `.py` qBittorrent plugins.
pub fn parse_plugin_metadata_static(id: &str, src: &str) -> (String, String, String, Vec<String>) {
    let ver_re = Regex::new(r"(?im)^#\s*VERSION\s*:\s*([0-9A-Za-z._-]+)").unwrap();
    let name_re = Regex::new(r#"(?m)^\s+name\s*=\s*['"]([^'"]+)['"]"#).unwrap();
    let url_re = Regex::new(r#"(?m)^\s+url\s*=\s*['"]([^'"]+)['"]"#).unwrap();

    let version = ver_re
        .captures(src)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
        .unwrap_or_else(|| "1.0".into());

    let name = name_re
        .captures(src)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| id.to_string());

    let url = url_re
        .captures(src)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim().to_string())
        .unwrap_or_default();

    let mut categories = Vec::new();
    for cat in [
        "all", "anime", "books", "games", "movies", "music", "pictures", "software", "tv",
    ] {
        if src.contains(&format!("'{cat}'")) || src.contains(&format!("\"{cat}\"")) {
            categories.push(cat.to_string());
        }
    }
    if categories.is_empty() {
        categories.push("all".to_string());
    }
    (name, version, url, categories)
}

fn looks_like_qbit_plugin(src: &str) -> bool {
    let trimmed = src.trim_start();
    if trimmed.starts_with("<!DOCTYPE")
        || trimmed.starts_with("<html")
        || trimmed.starts_with("<HTML")
    {
        return false;
    }
    src.contains("def search(")
        || src.contains("prettyPrinter")
        || src.contains("supported_categories")
}

async fn inspect_plugin_with_python(
    app_data_dir: &Path,
    plugin_path: &Path,
) -> Option<InspectedPluginMeta> {
    if let Some(runner) = EMBEDDED_PYTHON_RUNNER.get() {
        let runner = Arc::clone(runner);
        let path = plugin_path.to_path_buf();
        let raw_json = tokio::time::timeout(
            Duration::from_secs(8),
            tokio::task::spawn_blocking(move || runner.inspect_plugin(&path)),
        )
        .await
        .ok()?
        .ok()?
        .ok()?;
        let env: EmbeddedInspectEnvelope = serde_json::from_str(&raw_json).ok()?;
        return if env.ok { env.meta } else { None };
    }
    let py = find_python_invocation()?;
    let runner = ensure_runtime_files(app_data_dir).ok()?;

    let mut cmd = TokioCommand::new(&py.program);
    configure_hidden_tokio_cmd(&mut cmd);
    for a in &py.prefix_args {
        cmd.arg(a);
    }
    cmd.arg(&runner)
        .arg("--inspect")
        .arg(plugin_path)
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let out = tokio::time::timeout(Duration::from_secs(6), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let json_line = stdout
        .lines()
        .find_map(|line| line.strip_prefix("__DBX_META__:"))?;
    serde_json::from_str::<InspectedPluginMeta>(json_line).ok()
}

fn load_manifest(app_data_dir: &Path) -> Vec<SearchPluginInfo> {
    let path = manifest_path(app_data_dir);
    let Ok(raw) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<SearchPluginInfo>>(&raw).unwrap_or_default()
}

fn save_manifest(app_data_dir: &Path, plugins: &[SearchPluginInfo]) -> Result<()> {
    let root = plugins_root_dir(app_data_dir);
    std::fs::create_dir_all(&root)?;
    let path = manifest_path(app_data_dir);
    let tmp = root.join("plugins.json.tmp");
    let json = serde_json::to_string_pretty(plugins)?;
    std::fs::write(&tmp, json)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

/// Lists all installed `.py` search plugins, automatically reconciling against `engines/*.py`.
pub fn list_plugins(app_data_dir: &Path) -> Vec<SearchPluginInfo> {
    let eng_dir = engines_dir(app_data_dir);
    let mut stored = load_manifest(app_data_dir);
    let mut changed = false;

    // Drop entries whose file no longer exists
    let before = stored.len();
    stored.retain(|p| Path::new(&p.file_path).is_file());
    if stored.len() != before {
        changed = true;
    }

    let known_ids: HashSet<String> = stored.iter().map(|p| p.id.clone()).collect();
    if let Ok(entries) = std::fs::read_dir(&eng_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("py") {
                continue;
            }
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            if stem.is_empty() || stem == "__init__" {
                continue;
            }
            let id = sanitize_plugin_id(stem);
            if known_ids.contains(&id) {
                continue;
            }
            if let Ok(src) = std::fs::read_to_string(&path) {
                let (name, version, url, categories) = parse_plugin_metadata_static(&id, &src);
                stored.push(SearchPluginInfo {
                    id,
                    name,
                    version,
                    url,
                    source_url: None,
                    enabled: true,
                    categories,
                    file_path: path.to_string_lossy().to_string(),
                });
                changed = true;
            }
        }
    }

    stored.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    if changed {
        let _ = save_manifest(app_data_dir, &stored);
    }
    stored
}

pub fn normalize_plugin_url(raw: &str) -> String {
    let trimmed = raw.trim();
    // Auto-convert GitHub `/blob/` links into `raw.githubusercontent.com`
    if let Some(rest) = trimmed
        .strip_prefix("https://github.com/")
        .or_else(|| trimmed.strip_prefix("http://github.com/"))
    {
        if let Some((repo, tail)) = rest.split_once("/blob/") {
            return format!("https://raw.githubusercontent.com/{repo}/{tail}");
        }
    }
    trimmed.to_string()
}

fn infer_id_from_url(url: &str) -> String {
    let no_query = url.split('?').next().unwrap_or(url);
    let last = no_query.rsplit('/').next().unwrap_or("plugin");
    sanitize_plugin_id(last)
}

pub async fn install_plugin_from_source(
    app_data_dir: &Path,
    id_hint: &str,
    src: &str,
    source_url: Option<String>,
    preserve_enabled: bool,
) -> Result<SearchPluginInfo> {
    if !looks_like_qbit_plugin(src) {
        return Err(DebridError::Other(
            "File does not appear to be a valid qBittorrent Python search plugin (.py).".into(),
        ));
    }

    let id = sanitize_plugin_id(id_hint);
    let eng_dir = engines_dir(app_data_dir);
    std::fs::create_dir_all(&eng_dir)?;
    let _ = ensure_runtime_files(app_data_dir);

    let dest_path = eng_dir.join(format!("{id}.py"));
    std::fs::write(&dest_path, src)?;

    let (name, version, url, categories) =
        if let Some(meta) = inspect_plugin_with_python(app_data_dir, &dest_path).await {
            (meta.name, meta.version, meta.url, meta.categories)
        } else {
            parse_plugin_metadata_static(&id, src)
        };

    let mut plugins = list_plugins(app_data_dir);
    let existing_enabled = plugins
        .iter()
        .find(|p| p.id == id)
        .map(|p| p.enabled)
        .unwrap_or(true);
    plugins.retain(|p| p.id != id);

    let info = SearchPluginInfo {
        id,
        name,
        version,
        url,
        source_url,
        enabled: if preserve_enabled {
            existing_enabled
        } else {
            true
        },
        categories,
        file_path: dest_path.to_string_lossy().to_string(),
    };
    plugins.push(info.clone());
    plugins.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    save_manifest(app_data_dir, &plugins)?;
    Ok(info)
}

pub async fn install_plugin_from_url(
    app_data_dir: &Path,
    client: &Client,
    raw_url: &str,
) -> Result<SearchPluginInfo> {
    let url = normalize_plugin_url(raw_url);
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("udp://") || lower.ends_with("/announce") {
        return Err(DebridError::Other(
            "That is a BitTorrent tracker announce URL, not a search plugin. Paste a .py search plugin URL from https://plugins.qbittorrent.org instead.".into(),
        ));
    }
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return Err(DebridError::Other(
            "Plugin URL must start with http:// or https://".into(),
        ));
    }
    let resp = client.get(&url).send().await?;
    if !resp.status().is_success() {
        return Err(DebridError::Other(format!(
            "Failed to download plugin (HTTP {})",
            resp.status()
        )));
    }
    let body = resp.text().await?;
    let id = infer_id_from_url(&url);
    install_plugin_from_source(app_data_dir, &id, &body, Some(url), false).await
}

pub async fn install_plugin_from_file(
    app_data_dir: &Path,
    source_path: &Path,
) -> Result<SearchPluginInfo> {
    if !source_path.is_file() {
        return Err(DebridError::Other(format!(
            "Plugin file not found: {}",
            source_path.display()
        )));
    }
    let src = std::fs::read_to_string(source_path)?;
    let stem = source_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("plugin");
    install_plugin_from_source(app_data_dir, stem, &src, None, false).await
}

pub fn toggle_plugin(app_data_dir: &Path, id: &str, enabled: bool) -> Result<Vec<SearchPluginInfo>> {
    let mut plugins = list_plugins(app_data_dir);
    for p in &mut plugins {
        if p.id == id {
            p.enabled = enabled;
        }
    }
    save_manifest(app_data_dir, &plugins)?;
    Ok(plugins)
}

pub fn remove_plugin(app_data_dir: &Path, id: &str) -> Result<Vec<SearchPluginInfo>> {
    let mut plugins = list_plugins(app_data_dir);
    if let Some(pos) = plugins.iter().position(|p| p.id == id) {
        let removed = plugins.remove(pos);
        let _ = std::fs::remove_file(&removed.file_path);
    }
    save_manifest(app_data_dir, &plugins)?;
    Ok(plugins)
}

fn qbittorrent_engine_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    #[cfg(windows)]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            dirs.push(
                PathBuf::from(local)
                    .join("qBittorrent")
                    .join("nova3")
                    .join("engines"),
            );
        }
        if let Ok(roaming) = std::env::var("APPDATA") {
            dirs.push(
                PathBuf::from(roaming)
                    .join("qBittorrent")
                    .join("nova3")
                    .join("engines"),
            );
        }
    }
    #[cfg(all(not(windows), not(target_os = "android")))]
    {
        if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
            if !xdg.trim().is_empty() {
                dirs.push(
                    PathBuf::from(xdg)
                        .join("qBittorrent")
                        .join("nova3")
                        .join("engines"),
                );
            }
        }
        if let Ok(home) = std::env::var("HOME") {
            let h = PathBuf::from(&home);
            dirs.push(
                h.join(".local")
                    .join("share")
                    .join("qBittorrent")
                    .join("nova3")
                    .join("engines"),
            );
            dirs.push(
                h.join(".var")
                    .join("app")
                    .join("org.qbittorrent.qBittorrent")
                    .join("data")
                    .join("qBittorrent")
                    .join("nova3")
                    .join("engines"),
            );
            dirs.push(
                h.join("Library")
                    .join("Application Support")
                    .join("qBittorrent")
                    .join("nova3")
                    .join("engines"),
            );
        }
    }
    dirs
}

pub fn scan_qbittorrent_plugins(app_data_dir: &Path) -> Vec<QbitImportCandidate> {
    let installed_ids: HashSet<String> = list_plugins(app_data_dir)
        .into_iter()
        .map(|p| p.id)
        .collect();
    let mut seen_ids = HashSet::new();
    let mut results = Vec::new();

    for dir in qbittorrent_engine_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("py") {
                continue;
            }
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            if stem.is_empty() || stem == "__init__" || stem.eq_ignore_ascii_case("jackett") {
                continue;
            }
            let id = sanitize_plugin_id(stem);
            if !seen_ids.insert(id.clone()) {
                continue;
            }
            let Ok(src) = std::fs::read_to_string(&path) else {
                continue;
            };
            if !looks_like_qbit_plugin(&src) {
                continue;
            }
            let (name, version, url, _) = parse_plugin_metadata_static(&id, &src);
            results.push(QbitImportCandidate {
                already_installed: installed_ids.contains(&id),
                id,
                name,
                version,
                url,
                file_path: path.to_string_lossy().to_string(),
            });
        }
    }

    results.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    results
}

pub async fn import_qbittorrent_plugins(
    app_data_dir: &Path,
    file_paths: &[String],
) -> Result<Vec<SearchPluginInfo>> {
    let paths: Vec<PathBuf> = if file_paths.is_empty() {
        scan_qbittorrent_plugins(app_data_dir)
            .into_iter()
            .map(|c| PathBuf::from(c.file_path))
            .collect()
    } else {
        file_paths.iter().map(PathBuf::from).collect()
    };

    for p in paths {
        let _ = install_plugin_from_file(app_data_dir, &p).await;
    }
    Ok(list_plugins(app_data_dir))
}

pub fn parse_versions_txt(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((name, ver)) = trimmed.split_once(':') {
            let id = sanitize_plugin_id(name);
            let v = ver.trim().to_string();
            if !id.is_empty() && !v.is_empty() {
                out.push((id, v));
            }
        }
    }
    out
}

/// Compares dotted numeric plugin versions (e.g. `1.8` < `1.10`, `3.9` < `3.10`).
pub fn is_newer_plugin_version(current: &str, remote: &str) -> bool {
    let parse_parts = |v: &str| -> Vec<u64> {
        v.trim()
            .trim_start_matches(['v', 'V'])
            .split('.')
            .map(|part| {
                part.chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect::<String>()
                    .parse::<u64>()
                    .unwrap_or(0)
            })
            .collect()
    };
    let c = parse_parts(current);
    let r = parse_parts(remote);
    let max_len = c.len().max(r.len());
    for i in 0..max_len {
        let cv = *c.get(i).unwrap_or(&0);
        let rv = *r.get(i).unwrap_or(&0);
        if rv > cv {
            return true;
        }
        if rv < cv {
            return false;
        }
    }
    false
}

/// Syncs official qBittorrent search plugins (`versions.txt`) and checks any custom URL-installed plugins.
pub async fn check_for_plugin_updates(
    app_data_dir: &Path,
    client: &Client,
) -> Result<PluginUpdateReport> {
    let mut report = PluginUpdateReport {
        checked: 0,
        installed: Vec::new(),
        updated: Vec::new(),
        up_to_date: 0,
        skipped: Vec::new(),
        errors: Vec::new(),
    };

    let existing_map: HashMap<String, SearchPluginInfo> = list_plugins(app_data_dir)
        .into_iter()
        .map(|p| (p.id.clone(), p))
        .collect();

    // 1. Official qBittorrent search-plugins registry (`versions.txt`)
    let versions_url = format!("{QBIT_OFFICIAL_BASE_URL}/versions.txt");
    match client.get(&versions_url).send().await {
        Ok(resp) if resp.status().is_success() => {
            let text = resp.text().await.unwrap_or_default();
            let entries = parse_versions_txt(&text);
            let mut official_ids = HashSet::new();

            for (id, remote_ver) in entries {
                official_ids.insert(id.clone());
                // Skip `jackett.py` since DebridRelay supports Jackett/Prowlarr natively via Torznab
                if id == "jackett" {
                    report
                        .skipped
                        .push("jackett (use built-in Torznab tab instead)".into());
                    continue;
                }
                report.checked += 1;
                let py_url = format!("{QBIT_OFFICIAL_BASE_URL}/{id}.py");

                if let Some(cur) = existing_map.get(&id) {
                    if !is_newer_plugin_version(&cur.version, &remote_ver) {
                        report.up_to_date += 1;
                        continue;
                    }
                    match client.get(&py_url).send().await {
                        Ok(r) if r.status().is_success() => {
                            let body = r.text().await.unwrap_or_default();
                            match install_plugin_from_source(
                                app_data_dir,
                                &id,
                                &body,
                                Some(py_url),
                                true,
                            )
                            .await
                            {
                                Ok(info) => report
                                    .updated
                                    .push(format!("{} (v{})", info.name, info.version)),
                                Err(e) => report.errors.push(format!("{id}: {e}")),
                            }
                        }
                        Ok(r) => report
                            .errors
                            .push(format!("{id}: HTTP {}", r.status())),
                        Err(e) => report.errors.push(format!("{id}: {e}")),
                    }
                } else {
                    match client.get(&py_url).send().await {
                        Ok(r) if r.status().is_success() => {
                            let body = r.text().await.unwrap_or_default();
                            match install_plugin_from_source(
                                app_data_dir,
                                &id,
                                &body,
                                Some(py_url),
                                false,
                            )
                            .await
                            {
                                Ok(info) => report
                                    .installed
                                    .push(format!("{} (v{})", info.name, info.version)),
                                Err(e) => report.errors.push(format!("{id}: {e}")),
                            }
                        }
                        Ok(r) => report
                            .errors
                            .push(format!("{id}: HTTP {}", r.status())),
                        Err(e) => report.errors.push(format!("{id}: {e}")),
                    }
                }
            }

            // 2. Also check any custom URL-installed plugins outside the official list
            for (id, cur) in &existing_map {
                if official_ids.contains(id) {
                    continue;
                }
                let Some(ref src_url) = cur.source_url else {
                    continue;
                };
                report.checked += 1;
                match client.get(src_url).send().await {
                    Ok(r) if r.status().is_success() => {
                        let body = r.text().await.unwrap_or_default();
                        let (_, remote_ver, _, _) = parse_plugin_metadata_static(id, &body);
                        if is_newer_plugin_version(&cur.version, &remote_ver) {
                            match install_plugin_from_source(
                                app_data_dir,
                                id,
                                &body,
                                Some(src_url.clone()),
                                true,
                            )
                            .await
                            {
                                Ok(info) => report
                                    .updated
                                    .push(format!("{} (v{})", info.name, info.version)),
                                Err(e) => report.errors.push(format!("{id}: {e}")),
                            }
                        } else {
                            report.up_to_date += 1;
                        }
                    }
                    Ok(r) => report.errors.push(format!("{id}: HTTP {}", r.status())),
                    Err(e) => report.errors.push(format!("{id}: {e}")),
                }
            }
        }
        Ok(resp) => {
            return Err(DebridError::Other(format!(
                "Could not reach qBittorrent plugin registry (HTTP {})",
                resp.status()
            )));
        }
        Err(e) => {
            return Err(DebridError::Other(format!(
                "Could not reach qBittorrent plugin registry: {e}"
            )));
        }
    }

    Ok(report)
}

/// Probes common local Jackett (`:9117`) and Prowlarr (`:9696`) ports to help users wire Torznab in 1 click.
pub async fn detect_local_torznab_servers(client: &Client) -> Vec<LocalTorznabCandidate> {
    let probes = [
        (
            "Jackett",
            "http://127.0.0.1:9117",
            "http://127.0.0.1:9117/api/v2.0/indexers/all/results/torznab/",
        ),
        (
            "Prowlarr",
            "http://127.0.0.1:9696",
            "http://127.0.0.1:9696/1/api",
        ),
    ];

    let mut out = Vec::new();
    for (kind, base, suggested) in probes {
        let reachable = tokio::time::timeout(
            Duration::from_millis(1200),
            client.get(base).send(),
        )
        .await
        .ok()
        .and_then(|r| r.ok())
        .is_some();

        out.push(LocalTorznabCandidate {
            kind: kind.into(),
            url: base.into(),
            suggested_torznab_url: suggested.into(),
            reachable,
        });
    }
    out
}

/// Decodes a 32-char RFC-4648 base32 BitTorrent info-hash into 40-char lowercase hex.
fn decode_base32_info_hash(b32: &str) -> Option<String> {
    if b32.len() != 32 {
        return None;
    }
    let mut bytes = Vec::with_capacity(20);
    let mut buffer: u32 = 0;
    let mut bits_left: u32 = 0;
    for ch in b32.chars() {
        let val = match ch.to_ascii_uppercase() {
            'A'..='Z' => (ch.to_ascii_uppercase() as u8 - b'A') as u32,
            '2'..='7' => (ch as u8 - b'2' + 26) as u32,
            _ => return None,
        };
        buffer = (buffer << 5) | val;
        bits_left += 5;
        if bits_left >= 8 {
            bits_left -= 8;
            bytes.push(((buffer >> bits_left) & 0xFF) as u8);
        }
    }
    if bytes.len() != 20 {
        return None;
    }
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn extract_any_info_hash(magnet_or_link: &str) -> String {
    if let Some(h) = extract_info_hash(magnet_or_link) {
        return h;
    }
    let lower = magnet_or_link.to_lowercase();
    if let Some(pos) = lower.find("btih:") {
        let rest = &magnet_or_link[pos + 5..];
        let token = rest.split('&').next().unwrap_or(rest).trim();
        if let Some(hex) = decode_base32_info_hash(token) {
            return hex;
        }
    }
    String::new()
}

fn parse_plugin_size(raw: &str) -> u64 {
    let cleaned = raw.trim();
    if cleaned.is_empty() || cleaned == "-1" {
        return 0;
    }
    if let Ok(n) = cleaned.replace(',', "").parse::<i64>() {
        return n.max(0) as u64;
    }
    parse_human_size(cleaned)
}

fn parse_non_negative_u32(raw: &str) -> u32 {
    raw.trim()
        .replace(',', "")
        .parse::<i64>()
        .map(|n| n.max(0) as u32)
        .unwrap_or(0)
}

fn parse_pub_date(raw: &str) -> Option<String> {
    let s = raw.trim();
    if s.is_empty() || s == "-1" || s == "0" {
        return None;
    }
    if let Ok(ts) = s.parse::<i64>() {
        if ts > 0 {
            return DateTime::<Utc>::from_timestamp(ts, 0).map(|dt| dt.to_rfc3339());
        }
    }
    Some(s.to_string())
}

fn category_to_qbit(cat: SearchCategory) -> &'static str {
    match cat {
        SearchCategory::All => "all",
        SearchCategory::Movies => "movies",
        SearchCategory::Tv => "tv",
        SearchCategory::Anime => "anime",
        SearchCategory::Games => "games",
        SearchCategory::Software => "software",
        SearchCategory::Music => "music",
        SearchCategory::Books => "books",
    }
}

fn convert_raw_plugin_results(
    raw_items: Vec<RawPluginResult>,
    source_id: &str,
    source_name: &str,
) -> Vec<SearchResult> {
    let mut results = Vec::new();
    for raw in raw_items {
        let title = raw.name.trim().to_string();
        let link = raw.link.trim().to_string();
        if title.is_empty() || link.is_empty() {
            continue;
        }
        let info_hash = extract_any_info_hash(&link);
        let details_url = if !raw.desc_link.trim().is_empty() {
            Some(raw.desc_link.trim().to_string())
        } else if !raw.engine_url.trim().is_empty() {
            Some(raw.engine_url.trim().to_string())
        } else {
            None
        };
        let torrent_url = if link.starts_with("http://") || link.starts_with("https://") {
            Some(link.clone())
        } else {
            None
        };

        results.push(SearchResult {
            id: if info_hash.len() == 40 {
                info_hash.clone()
            } else {
                format!("{}:{}", source_id, results.len())
            },
            title,
            magnet: link,
            torrent_url,
            info_hash,
            size: parse_plugin_size(&raw.size),
            seeders: parse_non_negative_u32(&raw.seeds),
            leechers: parse_non_negative_u32(&raw.leech),
            source: source_name.to_string(),
            source_id: source_id.to_string(),
            source_ids: vec![source_id.to_string()],
            category: String::new(),
            languages: Vec::new(),
            media_tags: Vec::new(),
            published_at: parse_pub_date(&raw.pub_date),
            details_url,
            cached: None,
            cached_provider: None,
        });
    }
    results
}

pub struct QbitPluginProvider {
    plugin: SearchPluginInfo,
    app_data_dir: PathBuf,
}

impl QbitPluginProvider {
    pub fn new(app_data_dir: PathBuf, plugin: SearchPluginInfo) -> Self {
        Self {
            plugin,
            app_data_dir,
        }
    }
}

#[async_trait]
impl SearchProvider for QbitPluginProvider {
    fn id(&self) -> String {
        format!("plugin:{}", self.plugin.id)
    }

    fn name(&self) -> String {
        self.plugin.name.clone()
    }

    fn description(&self) -> String {
        if self.plugin.url.is_empty() {
            format!("qBittorrent plugin v{}", self.plugin.version)
        } else {
            format!(
                "qBittorrent plugin v{} ({})",
                self.plugin.version, self.plugin.url
            )
        }
    }

    fn categories(&self) -> Vec<String> {
        if self.plugin.categories.is_empty() {
            vec!["All".into()]
        } else {
            self.plugin.categories.clone()
        }
    }

    fn supports_category(&self, category: SearchCategory) -> bool {
        if category == SearchCategory::All || self.plugin.categories.is_empty() {
            return true;
        }
        let wanted = category_to_qbit(category);
        self.plugin
            .categories
            .iter()
            .any(|c| c.eq_ignore_ascii_case("all") || c.eq_ignore_ascii_case(wanted))
    }

    async fn search(&self, query: &str, category: SearchCategory) -> Result<Vec<SearchResult>> {
        let source_id = self.id();
        let source_name = self.plugin.name.clone();

        if let Some(runner) = EMBEDDED_PYTHON_RUNNER.get() {
            let runner = Arc::clone(runner);
            let plugin_path = PathBuf::from(&self.plugin.file_path);
            let q = query.to_string();
            let cat = category_to_qbit(category).to_string();
            let raw_json = tokio::time::timeout(
                Duration::from_secs(14),
                tokio::task::spawn_blocking(move || runner.run_plugin_search(&plugin_path, &q, &cat)),
            )
            .await
            .map_err(|_| DebridError::Other(format!("Plugin {} timed out", source_name)))?
            .map_err(|e| DebridError::Other(format!("Plugin task failed: {e}")))?
            .map_err(DebridError::Other)?;

            let env: EmbeddedSearchEnvelope = serde_json::from_str(&raw_json)
                .map_err(|e| DebridError::Other(format!("Invalid plugin response: {e}")))?;
            let results = convert_raw_plugin_results(env.results, &source_id, &source_name);
            if results.is_empty() && !env.ok {
                return Err(DebridError::Other(
                    env.error.unwrap_or_else(|| "Plugin returned an error".into()),
                ));
            }
            return Ok(results);
        }

        let py = find_python_invocation().ok_or_else(|| {
            DebridError::Other("Python 3 is required to run .py search plugins.".into())
        })?;
        let runner = ensure_runtime_files(&self.app_data_dir)?;

        let mut cmd = TokioCommand::new(&py.program);
        configure_hidden_tokio_cmd(&mut cmd);
        for a in &py.prefix_args {
            cmd.arg(a);
        }
        cmd.arg(&runner)
            .arg("--search")
            .arg(&self.plugin.file_path)
            .arg(category_to_qbit(category))
            .arg(query)
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let output = cmd.output().await.map_err(|e| {
            DebridError::Other(format!("Failed to start Python plugin {}: {e}", self.plugin.name))
        })?;

        let stdout = String::from_utf8_lossy(&output.stdout);
        let raw_items: Vec<RawPluginResult> = stdout
            .lines()
            .filter_map(|line| line.strip_prefix("__DBX_RES__:"))
            .filter_map(|json_str| serde_json::from_str::<RawPluginResult>(json_str).ok())
            .collect();
        let results = convert_raw_plugin_results(raw_items, &source_id, &source_name);

        if results.is_empty() && !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            let err_line = stderr
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("Plugin exited with an error");
            return Err(DebridError::Other(err_line.trim().to_string()));
        }

        Ok(results)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_versions_txt_and_compares_versions() {
        let sample = "alpha: 1.24\njackett: 4.14\nlinuxiso: 3.10\narchive: 1.8\n";
        let parsed = parse_versions_txt(sample);
        assert_eq!(parsed.len(), 4);
        assert_eq!(parsed[0], ("alpha".into(), "1.24".into()));
        assert!(is_newer_plugin_version("1.8", "1.10"));
        assert!(is_newer_plugin_version("3.9", "3.10"));
        assert!(!is_newer_plugin_version("3.10", "3.10"));
        assert!(!is_newer_plugin_version("4.15", "4.2"));
    }

    #[test]
    fn normalizes_github_blob_urls_and_base32_hashes() {
        assert_eq!(
            normalize_plugin_url("https://github.com/user/repo/blob/main/engines/sample.py"),
            "https://raw.githubusercontent.com/user/repo/main/engines/sample.py"
        );
        // 32-char base32 encoding of 20 zero bytes is "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"
        assert_eq!(
            extract_any_info_hash("magnet:?xt=urn:btih:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"),
            "0000000000000000000000000000000000000000"
        );
    }

    #[tokio::test]
    async fn runs_mock_qbit_plugin_end_to_end() {
        if find_python_invocation().is_none() {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let mock_src = r#"# VERSION: 2.3
from novaprinter import prettyPrinter

class demo_tracker(object):
    url = 'https://example.org'
    name = 'Demo Open ISO Tracker'
    supported_categories = {'all': '0', 'software': '1'}

    def search(self, what, cat='all'):
        prettyPrinter({
            'link': 'magnet:?xt=urn:btih:0123456789abcdef0123456789abcdef01234567&dn=Ubuntu+24.04',
            'name': f'Ubuntu 24.04 LTS ({what}) عربي',
            'size': '5.7 GB',
            'seeds': '420',
            'leech': '15',
            'engine_url': self.url,
            'desc_link': 'https://example.org/t/1',
            'pub_date': '1714000000',
        })
"#;
        let info = install_plugin_from_source(tmp.path(), "demo_tracker", mock_src, None, false)
            .await
            .unwrap();
        assert_eq!(info.name, "Demo Open ISO Tracker");
        assert_eq!(info.version, "2.3");
        assert_eq!(info.url, "https://example.org");

        let provider = QbitPluginProvider::new(tmp.path().to_path_buf(), info);
        let hits = provider
            .search("ubuntu 24", SearchCategory::Software)
            .await
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].info_hash, "0123456789abcdef0123456789abcdef01234567");
        assert_eq!(hits[0].seeders, 420);
        assert_eq!(hits[0].leechers, 15);
        assert!(hits[0].title.contains("عربي"));
        assert!(hits[0].size > 5_000_000_000);
    }
}
