# Keep DebridBox JNI bridge, Foreground Service, Activity, and Tauri runtime classes
-keep class app.debridbox.desktop.AndroidBridge { *; }
-keep class app.debridbox.desktop.DownloadForegroundService { *; }
-keep class app.debridbox.desktop.MainActivity { *; }
-keep class app.debridbox.desktop.TauriActivity { *; }
-keep class app.debridbox.desktop.WryActivity { *; }
-keep class app.debridbox.desktop.Rust* { *; }
-keep class app.tauri.** { *; }
-keepclassmembers class * {
    @android.webkit.JavascriptInterface <methods>;
}
