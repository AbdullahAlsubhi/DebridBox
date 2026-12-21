# Keep DebridRelay JNI bridge, Foreground Service, Activity, Chaquopy Python, and Tauri runtime classes
-keep class app.debridrelay.desktop.AndroidBridge { *; }
-keep class app.debridrelay.desktop.DownloadForegroundService { *; }
-keep class app.debridrelay.desktop.MainActivity { *; }
-keep class app.debridrelay.desktop.TauriActivity { *; }
-keep class app.debridrelay.desktop.WryActivity { *; }
-keep class app.debridrelay.desktop.Rust* { *; }
-keep class app.tauri.** { *; }
-keep class com.chaquo.python.** { *; }
-keepclassmembers class * {
    @android.webkit.JavascriptInterface <methods>;
}
