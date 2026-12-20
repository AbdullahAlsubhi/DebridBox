//! Cross-platform bridge to Android native services (Storage, MediaStore, Foreground Service,
//! WakeLock, FileProvider "Open with", Clipboard, and System Bars).
//!
//! On non-Android platforms every function compiles to a zero-cost stub so desktop builds stay
//! completely clean and dependency-free.

use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};

/// Tracks whether the Android Activity is currently in the foreground (used to skip redundant
/// WebView JS event serialization while the screen is off or app is backgrounded, cutting battery
/// draw while the Foreground Service notification stays live).
static APP_IN_FOREGROUND: AtomicBool = AtomicBool::new(true);

pub fn is_app_in_foreground() -> bool {
    APP_IN_FOREGROUND.load(Ordering::Relaxed)
}

pub fn set_app_in_foreground(val: bool) {
    APP_IN_FOREGROUND.store(val, Ordering::Relaxed);
}

#[derive(Debug, Clone, Serialize)]
pub struct PlatformInfo {
    pub os: String,
    pub is_mobile: bool,
    pub default_download_dir: String,
    pub storage_permission_granted: bool,
    pub notification_permission_granted: bool,
}

#[cfg(target_os = "android")]
mod imp {
    use std::sync::OnceLock;

    use jni::objects::{GlobalRef, JClass, JObject, JString, JValue};
    use jni::{JNIEnv, JavaVM};

    struct BridgeState {
        vm: JavaVM,
        context: GlobalRef,
        bridge_class: GlobalRef,
    }

    static BRIDGE: OnceLock<BridgeState> = OnceLock::new();

    /// Initializes and caches the Android `JavaVM`, application `Context`, and `AndroidBridge`
    /// `Class` GlobalRef so background Tokio threads can invoke static Kotlin methods safely
    /// (background threads use the system ClassLoader and cannot `FindClass` app classes directly).
    pub fn init() {
        if BRIDGE.get().is_some() {
            return;
        }
        let ctx = ndk_context::android_context();
        let vm = match unsafe { JavaVM::from_raw(ctx.vm().cast()) } {
            Ok(vm) => vm,
            Err(e) => {
                eprintln!("[DebridRelay AndroidBridge] JavaVM::from_raw failed: {e}");
                return;
            }
        };
        let (global_ctx, cls_global) = {
            let mut env = match vm.attach_current_thread() {
                Ok(e) => e,
                Err(e) => {
                    eprintln!("[DebridRelay AndroidBridge] attach_current_thread failed: {e}");
                    return;
                }
            };
            let raw_obj = unsafe { JObject::from_raw(ctx.context().cast()) };
            let global_ctx = match env.new_global_ref(&raw_obj) {
                Ok(g) => g,
                Err(e) => {
                    eprintln!("[DebridRelay AndroidBridge] new_global_ref(context) failed: {e}");
                    std::mem::forget(raw_obj);
                    return;
                }
            };
            // Never drop the borrowed raw_obj reference owned by ndk_context
            std::mem::forget(raw_obj);

            let cls_global = match load_app_class(&mut env, &global_ctx, "app.debridrelay.desktop.AndroidBridge") {
                Ok(c) => c,
                Err(e) => {
                    if env.exception_check().unwrap_or(false) {
                        let _ = env.exception_describe();
                        let _ = env.exception_clear();
                    }
                    eprintln!("[DebridRelay AndroidBridge] Failed loading AndroidBridge class: {e}");
                    return;
                }
            };
            (global_ctx, cls_global)
        };

        let _ = BRIDGE.set(BridgeState {
            vm,
            context: global_ctx,
            bridge_class: cls_global,
        });

        debrid_core::search::qbit_plugin::register_embedded_python_runner(
            std::sync::Arc::new(AndroidEmbeddedPythonRunner),
        );
    }

    fn load_app_class(
        env: &mut JNIEnv,
        context: &GlobalRef,
        dot_name: &str,
    ) -> Result<GlobalRef, String> {
        // Call `Context.getClassLoader()` directly on the Context INSTANCE (NOT `context.getClass().getClassLoader()`,
        // which returns BootClassLoader for `android.app.ContextImpl`!).
        let loader = env
            .call_method(
                context.as_obj(),
                "getClassLoader",
                "()Ljava/lang/ClassLoader;",
                &[],
            )
            .and_then(|v| v.l())
            .map_err(|e| format!("context.getClassLoader: {e}"))?;
        let jname = env
            .new_string(dot_name)
            .map_err(|e| format!("new_string: {e}"))?;
        let loaded = env
            .call_method(
                loader,
                "loadClass",
                "(Ljava/lang/String;)Ljava/lang/Class;",
                &[JValue::Object(&jname)],
            )
            .and_then(|v| v.l())
            .map_err(|e| format!("loadClass({dot_name}): {e}"))?;
        env.new_global_ref(loaded)
            .map_err(|e| format!("new_global_ref(class): {e}"))
    }

    fn with_bridge<T, F>(f: F) -> Result<T, String>
    where
        F: FnOnce(&mut JNIEnv, &JClass, &JObject) -> Result<T, String>,
    {
        if BRIDGE.get().is_none() {
            init();
        }
        let state = BRIDGE
            .get()
            .ok_or_else(|| "AndroidBridge is not initialized".to_string())?;
        let mut env = state
            .vm
            .attach_current_thread()
            .map_err(|e| format!("JNI attach failed: {e}"))?;
        let cls: &JClass = state.bridge_class.as_obj().into();
        let res = f(&mut env, cls, state.context.as_obj());
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_describe();
            let _ = env.exception_clear();
        }
        res
    }

    fn jstring_to_option(env: &mut JNIEnv, obj: JObject) -> Option<String> {
        if obj.is_null() {
            return None;
        }
        let jstr = JString::from(obj);
        env.get_string(&jstr)
            .ok()
            .map(|s| s.to_string_lossy().into_owned())
    }

    pub fn get_default_download_dir() -> String {
        with_bridge(|env, cls, ctx| {
            let out = env
                .call_static_method(
                    cls,
                    "getDefaultDownloadDir",
                    "(Landroid/content/Context;)Ljava/lang/String;",
                    &[JValue::Object(ctx)],
                )
                .and_then(|v| v.l())
                .map_err(|e| format!("getDefaultDownloadDir: {e}"))?;
            Ok(jstring_to_option(env, out)
                .unwrap_or_else(|| "/storage/emulated/0/Download/DebridRelay".to_string()))
        })
        .unwrap_or_else(|_| "/storage/emulated/0/Download/DebridRelay".to_string())
    }

    pub fn has_storage_permission() -> bool {
        with_bridge(|env, cls, ctx| {
            env.call_static_method(
                cls,
                "hasStoragePermission",
                "(Landroid/content/Context;)Z",
                &[JValue::Object(ctx)],
            )
            .and_then(|v| v.z())
            .map_err(|e| format!("hasStoragePermission: {e}"))
        })
        .unwrap_or(false)
    }

    pub fn has_notification_permission() -> bool {
        with_bridge(|env, cls, ctx| {
            env.call_static_method(
                cls,
                "hasNotificationPermission",
                "(Landroid/content/Context;)Z",
                &[JValue::Object(ctx)],
            )
            .and_then(|v| v.z())
            .map_err(|e| format!("hasNotificationPermission: {e}"))
        })
        .unwrap_or(true)
    }

    pub fn request_storage_permission() -> Result<(), String> {
        with_bridge(|env, cls, ctx| {
            env.call_static_method(
                cls,
                "requestStoragePermission",
                "(Landroid/content/Context;)V",
                &[JValue::Object(ctx)],
            )
            .map_err(|e| format!("requestStoragePermission: {e}"))?;
            Ok(())
        })
    }

    pub fn request_notification_permission() -> Result<(), String> {
        with_bridge(|env, cls, ctx| {
            env.call_static_method(
                cls,
                "requestNotificationPermission",
                "(Landroid/content/Context;)V",
                &[JValue::Object(ctx)],
            )
            .map_err(|e| format!("requestNotificationPermission: {e}"))?;
            Ok(())
        })
    }

    pub fn scan_media_file(path: &str) {
        let _ = with_bridge(|env, cls, ctx| {
            let jpath = env.new_string(path).map_err(|e| e.to_string())?;
            env.call_static_method(
                cls,
                "scanMediaFile",
                "(Landroid/content/Context;Ljava/lang/String;)V",
                &[JValue::Object(ctx), JValue::Object(&jpath)],
            )
            .map_err(|e| format!("scanMediaFile: {e}"))?;
            Ok(())
        });
    }

    pub fn update_download_service(
        active_count: usize,
        title: &str,
        subtitle: &str,
        progress_pct: i32,
    ) {
        let _ = with_bridge(|env, cls, ctx| {
            let jtitle = env.new_string(title).map_err(|e| e.to_string())?;
            let jsub = env.new_string(subtitle).map_err(|e| e.to_string())?;
            env.call_static_method(
                cls,
                "updateDownloadService",
                "(Landroid/content/Context;ILjava/lang/String;Ljava/lang/String;I)V",
                &[
                    JValue::Object(ctx),
                    JValue::Int(active_count as i32),
                    JValue::Object(&jtitle),
                    JValue::Object(&jsub),
                    JValue::Int(progress_pct),
                ],
            )
            .map_err(|e| format!("updateDownloadService: {e}"))?;
            Ok(())
        });
    }

    pub fn show_completed_notification(title: &str, body: &str, file_path: &str) {
        let _ = with_bridge(|env, cls, ctx| {
            let jtitle = env.new_string(title).map_err(|e| e.to_string())?;
            let jbody = env.new_string(body).map_err(|e| e.to_string())?;
            let jpath = env.new_string(file_path).map_err(|e| e.to_string())?;
            env.call_static_method(
                cls,
                "showCompletedNotification",
                "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V",
                &[
                    JValue::Object(ctx),
                    JValue::Object(&jtitle),
                    JValue::Object(&jbody),
                    JValue::Object(&jpath),
                ],
            )
            .map_err(|e| format!("showCompletedNotification: {e}"))?;
            Ok(())
        });
    }

    pub fn open_file(path: &str) -> Result<(), String> {
        with_bridge(|env, cls, ctx| {
            let jpath = env.new_string(path).map_err(|e| e.to_string())?;
            let err = env
                .call_static_method(
                    cls,
                    "openFile",
                    "(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(ctx), JValue::Object(&jpath)],
                )
                .and_then(|v| v.l())
                .map_err(|e| format!("openFile JNI: {e}"))?;
            if let Some(msg) = jstring_to_option(env, err) {
                if !msg.is_empty() {
                    return Err(msg);
                }
            }
            Ok(())
        })
    }

    pub fn reveal_folder(path: &str) -> Result<(), String> {
        with_bridge(|env, cls, ctx| {
            let jpath = env.new_string(path).map_err(|e| e.to_string())?;
            let err = env
                .call_static_method(
                    cls,
                    "revealFolder",
                    "(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(ctx), JValue::Object(&jpath)],
                )
                .and_then(|v| v.l())
                .map_err(|e| format!("revealFolder JNI: {e}"))?;
            if let Some(msg) = jstring_to_option(env, err) {
                if !msg.is_empty() {
                    return Err(msg);
                }
            }
            Ok(())
        })
    }

    pub fn stream_url(url: &str) -> Result<(), String> {
        stream_url_with_title(url, "")
    }

    pub fn stream_url_with_title(url: &str, title: &str) -> Result<(), String> {
        with_bridge(|env, cls, ctx| {
            let jurl = env.new_string(url).map_err(|e| e.to_string())?;
            let jtitle = env.new_string(title).map_err(|e| e.to_string())?;
            let err = env
                .call_static_method(
                    cls,
                    "streamUrlWithTitle",
                    "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(ctx), JValue::Object(&jurl), JValue::Object(&jtitle)],
                )
                .and_then(|v| v.l())
                .map_err(|e| format!("streamUrlWithTitle JNI: {e}"))?;
            if let Some(msg) = jstring_to_option(env, err) {
                if !msg.is_empty() {
                    return Err(msg);
                }
            }
            Ok(())
        })
    }

    /// Launches Android's package installer for `path`. Returns `Ok(Some(hint))` when the user was
    /// routed to "Install unknown apps" settings, `Ok(None)` when the installer opened, or `Err`.
    pub fn install_apk(path: &str) -> Result<Option<String>, String> {
        with_bridge(|env, cls, ctx| {
            let jpath = env.new_string(path).map_err(|e| e.to_string())?;
            let out = env
                .call_static_method(
                    cls,
                    "installApk",
                    "(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(ctx), JValue::Object(&jpath)],
                )
                .and_then(|v| v.l())
                .map_err(|e| format!("installApk JNI: {e}"))?;
            if let Some(msg) = jstring_to_option(env, out) {
                if let Some(hint) = msg.strip_prefix("PERM:") {
                    return Ok(Some(hint.to_string()));
                }
                if let Some(err) = msg.strip_prefix("ERR:") {
                    return Err(err.to_string());
                }
                if !msg.is_empty() {
                    return Err(msg);
                }
            }
            Ok(None)
        })
    }

    pub fn copy_to_clipboard(text: &str) -> Result<(), String> {
        with_bridge(|env, cls, ctx| {
            let jtext = env.new_string(text).map_err(|e| e.to_string())?;
            let err = env
                .call_static_method(
                    cls,
                    "copyToClipboard",
                    "(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(ctx), JValue::Object(&jtext)],
                )
                .and_then(|v| v.l())
                .map_err(|e| format!("copyToClipboard JNI: {e}"))?;
            if let Some(msg) = jstring_to_option(env, err) {
                if !msg.is_empty() {
                    return Err(msg);
                }
            }
            Ok(())
        })
    }

    pub fn share_text(title: &str, text: &str) -> Result<(), String> {
        with_bridge(|env, cls, ctx| {
            let jtitle = env.new_string(title).map_err(|e| e.to_string())?;
            let jtext = env.new_string(text).map_err(|e| e.to_string())?;
            let err = env
                .call_static_method(
                    cls,
                    "shareText",
                    "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(ctx), JValue::Object(&jtitle), JValue::Object(&jtext)],
                )
                .and_then(|v| v.l())
                .map_err(|e| format!("shareText JNI: {e}"))?;
            if let Some(msg) = jstring_to_option(env, err) {
                if !msg.is_empty() {
                    return Err(msg);
                }
            }
            Ok(())
        })
    }

    pub fn take_pending_intakes_json() -> String {
        with_bridge(|env, cls, ctx| {
            let out = env
                .call_static_method(
                    cls,
                    "takePendingIntakesJson",
                    "(Landroid/content/Context;)Ljava/lang/String;",
                    &[JValue::Object(ctx)],
                )
                .and_then(|v| v.l())
                .map_err(|e| format!("takePendingIntakesJson: {e}"))?;
            Ok(jstring_to_option(env, out).unwrap_or_else(|| "[]".into()))
        })
        .unwrap_or_else(|_| "[]".into())
    }

    /// Reads clipboard text on Android. When `only_if_changed` is true, checks Android 12+
    /// `primaryClipDescription.timestamp` first so unchanged reads NEVER trigger the One UI /
    /// Android 12+ "pasted from clipboard" system toast!
    pub fn read_clipboard_text(only_if_changed: bool) -> Result<Option<String>, String> {
        with_bridge(|env, cls, ctx| {
            let out = env
                .call_static_method(
                    cls,
                    "readClipboardText",
                    "(Landroid/content/Context;Z)Ljava/lang/String;",
                    &[JValue::Object(ctx), JValue::Bool(u8::from(only_if_changed))],
                )
                .and_then(|v| v.l())
                .map_err(|e| format!("readClipboardText: {e}"))?;
            Ok(jstring_to_option(env, out).filter(|s| !s.trim().is_empty()))
        })
    }

    pub fn set_oled_theme(is_oled: bool) {
        let _ = with_bridge(|env, cls, ctx| {
            env.call_static_method(
                cls,
                "setOledTheme",
                "(Landroid/content/Context;Z)V",
                &[JValue::Object(ctx), JValue::Bool(u8::from(is_oled))],
            )
            .map_err(|e| format!("setOledTheme: {e}"))?;
            Ok(())
        });
    }

    pub fn get_python_version() -> Option<String> {
        with_bridge(|env, cls, ctx| {
            let out = env
                .call_static_method(
                    cls,
                    "getPythonVersion",
                    "(Landroid/content/Context;)Ljava/lang/String;",
                    &[JValue::Object(ctx)],
                )
                .and_then(|v| v.l())
                .map_err(|e| format!("getPythonVersion: {e}"))?;
            Ok(jstring_to_option(env, out).filter(|s| !s.trim().is_empty()))
        })
        .ok()
        .flatten()
    }

    pub fn inspect_python_plugin(plugin_path: &str) -> Result<String, String> {
        with_bridge(|env, cls, ctx| {
            let jpath = env
                .new_string(plugin_path)
                .map_err(|e| format!("new_string: {e}"))?;
            let out = env
                .call_static_method(
                    cls,
                    "inspectPythonPlugin",
                    "(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(ctx), JValue::Object(&jpath)],
                )
                .and_then(|v| v.l())
                .map_err(|e| format!("inspectPythonPlugin: {e}"))?;
            jstring_to_option(env, out).ok_or_else(|| "Empty response from Python".into())
        })
    }

    pub fn run_python_plugin_search(
        plugin_path: &str,
        query: &str,
        category: &str,
    ) -> Result<String, String> {
        with_bridge(|env, cls, ctx| {
            let jpath = env
                .new_string(plugin_path)
                .map_err(|e| format!("new_string: {e}"))?;
            let jq = env
                .new_string(query)
                .map_err(|e| format!("new_string: {e}"))?;
            let jcat = env
                .new_string(category)
                .map_err(|e| format!("new_string: {e}"))?;
            let out = env
                .call_static_method(
                    cls,
                    "runPythonPluginSearch",
                    "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                    &[
                        JValue::Object(ctx),
                        JValue::Object(&jpath),
                        JValue::Object(&jq),
                        JValue::Object(&jcat),
                    ],
                )
                .and_then(|v| v.l())
                .map_err(|e| format!("runPythonPluginSearch: {e}"))?;
            jstring_to_option(env, out).ok_or_else(|| "Empty response from Python".into())
        })
    }

    struct AndroidEmbeddedPythonRunner;

    impl debrid_core::search::qbit_plugin::EmbeddedPythonRunner for AndroidEmbeddedPythonRunner {
        fn python_version(&self) -> Option<String> {
            get_python_version()
        }

        fn inspect_plugin(&self, plugin_path: &std::path::Path) -> Result<String, String> {
            inspect_python_plugin(&plugin_path.to_string_lossy())
        }

        fn run_plugin_search(
            &self,
            plugin_path: &std::path::Path,
            query: &str,
            category: &str,
        ) -> Result<String, String> {
            run_python_plugin_search(&plugin_path.to_string_lossy(), query, category)
        }
    }

    /// Native JNI entry point called by `MainActivity.onResume` / `onPause` to gate WebView
    /// progress IPC while the screen is off / app is in the background.
    #[no_mangle]
    pub extern "system" fn Java_app_debridrelay_desktop_AndroidBridge_nativeSetForeground(
        _env: JNIEnv,
        _class: JClass,
        in_foreground: jni::sys::jboolean,
    ) {
        super::set_app_in_foreground(in_foreground != 0);
    }
}

#[cfg(not(target_os = "android"))]
mod imp {
    pub fn init() {}

    pub fn get_default_download_dir() -> String {
        debrid_core::models::AppSettings::default().download_dir
    }

    pub fn has_storage_permission() -> bool {
        true
    }

    pub fn has_notification_permission() -> bool {
        true
    }

    pub fn request_storage_permission() -> Result<(), String> {
        Ok(())
    }

    pub fn request_notification_permission() -> Result<(), String> {
        Ok(())
    }

    pub fn scan_media_file(_path: &str) {}

    pub fn update_download_service(
        _active_count: usize,
        _title: &str,
        _subtitle: &str,
        _progress_pct: i32,
    ) {
    }

    pub fn show_completed_notification(_title: &str, _body: &str, _file_path: &str) {}

    pub fn open_file(_path: &str) -> Result<(), String> {
        Err("Not Android".into())
    }

    pub fn reveal_folder(_path: &str) -> Result<(), String> {
        Err("Not Android".into())
    }

    pub fn stream_url(_url: &str) -> Result<(), String> {
        Err("Not Android".into())
    }

    pub fn stream_url_with_title(_url: &str, _title: &str) -> Result<(), String> {
        Err("Not Android".into())
    }

    pub fn install_apk(_path: &str) -> Result<Option<String>, String> {
        Err("Not Android".into())
    }

    pub fn copy_to_clipboard(_text: &str) -> Result<(), String> {
        Err("Not Android".into())
    }

    pub fn share_text(_title: &str, _text: &str) -> Result<(), String> {
        Err("Not Android".into())
    }

    pub fn take_pending_intakes_json() -> String {
        "[]".into()
    }

    pub fn read_clipboard_text(_only_if_changed: bool) -> Result<Option<String>, String> {
        Ok(None)
    }

    pub fn set_oled_theme(_is_oled: bool) {}
}

pub use imp::*;
