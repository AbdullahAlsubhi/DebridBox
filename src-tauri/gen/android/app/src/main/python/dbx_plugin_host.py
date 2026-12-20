import gzip
import html
import importlib.util
import inspect
import json
import os
import re
import ssl
import sys
import tempfile
import threading
import types
import urllib.parse
import urllib.request
import zlib

try:
    import certifi

    _CAFILE = certifi.where()
    os.environ.setdefault("SSL_CERT_FILE", _CAFILE)
    os.environ.setdefault("REQUESTS_CA_BUNDLE", _CAFILE)
except Exception:
    _CAFILE = None

_THREAD_LOCAL = threading.local()
_LOAD_LOCK = threading.Lock()


def _make_ssl_context(ssl_context=None):
    if ssl_context is not None:
        return ssl_context
    if _CAFILE:
        return ssl.create_default_context(cafile=_CAFILE)
    return ssl.create_default_context()


def _build_novaprinter_module():
    mod = types.ModuleType("novaprinter")

    def prettyPrinter(dictionary):
        if not isinstance(dictionary, dict):
            return
        payload = {}
        for k, v in dictionary.items():
            payload[str(k)] = "" if v is None else str(v)
        bucket = getattr(_THREAD_LOCAL, "results", None)
        if bucket is not None:
            bucket.append(payload)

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

    mod.prettyPrinter = prettyPrinter
    mod.anySizeToBytes = anySizeToBytes
    return mod


def _build_helpers_module():
    mod = types.ModuleType("helpers")
    headers = {
        "User-Agent": "Mozilla/5.0 (Linux; Android 14; Pixel 8) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Mobile Safari/537.36"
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
        ctx = _make_ssl_context(ssl_context)
        with urllib.request.urlopen(req, timeout=10, context=ctx) as resp:
            raw = resp.read()
            raw = _decompress(raw, resp.headers.get("Content-Encoding", ""))
            charset = resp.headers.get_content_charset() or "utf-8"
            try:
                text = raw.decode(charset, errors="replace")
            except Exception:
                text = raw.decode("utf-8", errors="replace")
            return html.unescape(text) if unescape_html_entities else text

    def retrieve_url_nodecode(
        url, custom_headers=None, request_data=None, ssl_context=None
    ):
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
        ctx = _make_ssl_context(ssl_context)
        fd, path = tempfile.mkstemp(suffix=".torrent", prefix="dbx_")
        try:
            with urllib.request.urlopen(req, timeout=12, context=ctx) as resp:
                raw = resp.read()
                raw = _decompress(raw, resp.headers.get("Content-Encoding", ""))
                with os.fdopen(fd, "wb") as f:
                    f.write(raw)
        except Exception:
            try:
                os.close(fd)
            except Exception:
                pass
            raise
        return path + " " + url

    mod.headers = headers
    mod.getBrowserUserAgent = getBrowserUserAgent
    mod.htmlentitydecode = htmlentitydecode
    mod.retrieve_url = retrieve_url
    mod.retrieve_url_nodecode = retrieve_url_nodecode
    mod.download_file = download_file
    return mod


def _ensure_compat_modules():
    with _LOAD_LOCK:
        if "novaprinter" not in sys.modules:
            sys.modules["novaprinter"] = _build_novaprinter_module()
        if "helpers" not in sys.modules:
            sys.modules["helpers"] = _build_helpers_module()


def _load_engine_class(plugin_path):
    _ensure_compat_modules()
    stem = os.path.splitext(os.path.basename(plugin_path))[0]
    mod_name = f"dbx_qbit_plugin_{stem}_{abs(hash(plugin_path)) & 0xFFFF:x}"
    spec = importlib.util.spec_from_file_location(mod_name, plugin_path)
    if spec is None or spec.loader is None:
        raise RuntimeError(f"Could not load plugin module from {plugin_path}")
    module = importlib.util.module_from_spec(spec)
    with _LOAD_LOCK:
        spec.loader.exec_module(module)
    for _, obj in inspect.getmembers(module, inspect.isclass):
        if obj.__module__ != module.__name__:
            continue
        if callable(getattr(obj, "search", None)):
            return obj
    raise RuntimeError(f"No qBittorrent search engine class found in {plugin_path}")


def get_version():
    return f"Python {sys.version_info.major}.{sys.version_info.minor}.{sys.version_info.micro}"


def inspect_plugin(plugin_path):
    try:
        cls = _load_engine_class(plugin_path)
        name = str(getattr(cls, "name", "") or "").strip()
        url = str(getattr(cls, "url", "") or "").strip()
        cats_dict = getattr(cls, "supported_categories", None)
        categories = (
            [str(k) for k in cats_dict.keys()]
            if isinstance(cats_dict, dict) and len(cats_dict) > 0
            else ["all"]
        )
        version = "1.0"
        try:
            with open(plugin_path, "r", encoding="utf-8", errors="replace") as f:
                head = f.read(4096)
            m = re.search(r"(?im)^#\s*VERSION\s*:\s*([0-9A-Za-z._-]+)", head)
            if m:
                version = m.group(1).strip()
        except Exception:
            pass
        return json.dumps(
            {
                "ok": True,
                "meta": {
                    "name": name or os.path.splitext(os.path.basename(plugin_path))[0],
                    "version": version,
                    "url": url,
                    "categories": categories,
                },
            },
            ensure_ascii=False,
        )
    except Exception as e:
        return json.dumps({"ok": False, "error": str(e)}, ensure_ascii=False)


def run_search(plugin_path, query, category):
    _THREAD_LOCAL.results = []
    try:
        cls = _load_engine_class(plugin_path)
        engine = cls()
        cats = getattr(engine, "supported_categories", None)
        cat = category or "all"
        if isinstance(cats, dict) and cat not in cats:
            cat = "all" if "all" in cats else next(iter(cats.keys()), "all")
        encoded_query = urllib.parse.quote(query)
        engine.search(encoded_query, cat)
        results = list(_THREAD_LOCAL.results)
        return json.dumps({"ok": True, "results": results}, ensure_ascii=False)
    except Exception as e:
        results = list(_THREAD_LOCAL.results)
        if results:
            return json.dumps({"ok": True, "results": results}, ensure_ascii=False)
        return json.dumps({"ok": False, "error": str(e)}, ensure_ascii=False)
    finally:
        _THREAD_LOCAL.results = None
