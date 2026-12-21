package app.debridrelay.desktop

import android.Manifest
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.MediaScannerConnection
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.provider.DocumentsContract
import android.provider.OpenableColumns
import android.provider.Settings
import android.util.Base64
import android.webkit.MimeTypeMap
import androidx.core.app.ActivityCompat
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import com.chaquo.python.Python
import com.chaquo.python.android.AndroidPlatform
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.lang.ref.WeakReference
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference

object AndroidBridge {
    private const val REQ_STORAGE = 1001
    private const val REQ_NOTIFICATIONS = 1002

    @Volatile
    var currentActivity: WeakReference<MainActivity>? = null

    private val lastClipTimestamp = AtomicLong(-1L)
    private val completedNotifId = AtomicInteger(4200)
    private val pendingIntakes = CopyOnWriteArrayList<JSONObject>()

    @JvmStatic
    external fun nativeSetForeground(inForeground: Boolean)

    fun onActivityForegroundChanged(inForeground: Boolean) {
        try {
            nativeSetForeground(inForeground)
        } catch (_: UnsatisfiedLinkError) {
            // Native library not loaded yet during early onCreate/onResume
        }
    }

    @JvmStatic
    fun getDefaultDownloadDir(context: Context): String {
        @Suppress("DEPRECATION")
        val pubDownloads = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS)
        val dir = if (pubDownloads != null) {
            File(pubDownloads, "DebridRelay")
        } else {
            File(context.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS) ?: context.filesDir, "DebridRelay")
        }
        try {
            if (!dir.exists()) {
                dir.mkdirs()
            }
        } catch (_: Exception) {
        }
        return dir.absolutePath
    }

    @JvmStatic
    fun hasStoragePermission(context: Context): Boolean {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            Environment.isExternalStorageManager()
        } else {
            ContextCompat.checkSelfPermission(
                context,
                Manifest.permission.WRITE_EXTERNAL_STORAGE
            ) == PackageManager.PERMISSION_GRANTED
        }
    }

    @JvmStatic
    fun hasNotificationPermission(context: Context): Boolean {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            ContextCompat.checkSelfPermission(
                context,
                Manifest.permission.POST_NOTIFICATIONS
            ) == PackageManager.PERMISSION_GRANTED
        } else {
            true
        }
    }

    private fun runOnMain(block: () -> Unit) {
        if (Looper.myLooper() == Looper.getMainLooper()) {
            block()
        } else {
            Handler(Looper.getMainLooper()).post(block)
        }
    }

    @JvmStatic
    fun requestStoragePermission(context: Context) {
        runOnMain {
            val act = currentActivity?.get()
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                try {
                    val intent = Intent(Settings.ACTION_MANAGE_APP_ALL_FILES_ACCESS_PERMISSION).apply {
                        data = Uri.parse("package:${context.packageName}")
                        if (act == null) addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    }
                    (act ?: context).startActivity(intent)
                } catch (_: Exception) {
                    try {
                        val fallback = Intent(Settings.ACTION_MANAGE_ALL_FILES_ACCESS_PERMISSION).apply {
                            if (act == null) addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                        }
                        (act ?: context).startActivity(fallback)
                    } catch (_: Exception) {
                    }
                }
            } else if (act != null) {
                ActivityCompat.requestPermissions(
                    act,
                    arrayOf(
                        Manifest.permission.READ_EXTERNAL_STORAGE,
                        Manifest.permission.WRITE_EXTERNAL_STORAGE
                    ),
                    REQ_STORAGE
                )
            }
        }
    }

    @JvmStatic
    fun requestNotificationPermission(context: Context) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            runOnMain {
                val act = currentActivity?.get()
                if (act != null) {
                    ActivityCompat.requestPermissions(
                        act,
                        arrayOf(Manifest.permission.POST_NOTIFICATIONS),
                        REQ_NOTIFICATIONS
                    )
                }
            }
        }
    }

    @JvmStatic
    fun scanMediaFile(context: Context, path: String) {
        try {
            val file = File(path)
            if (!file.exists()) return
            val mime = guessMimeType(path)
            MediaScannerConnection.scanFile(
                context.applicationContext,
                arrayOf(file.absolutePath),
                arrayOf(mime),
                null
            )
        } catch (_: Exception) {
        }
    }

    @JvmStatic
    fun updateDownloadService(
        context: Context,
        activeCount: Int,
        title: String,
        subtitle: String,
        progressPct: Int
    ) {
        DownloadForegroundService.update(context, activeCount, title, subtitle, progressPct)
    }

    @JvmStatic
    fun showCompletedNotification(context: Context, title: String, body: String, filePath: String) {
        try {
            if (!hasNotificationPermission(context)) return
            val appCtx = context.applicationContext
            DownloadForegroundService.ensureChannels(appCtx)

            val pendingIntent = buildOpenFilePendingIntent(appCtx, filePath)
            val notification = NotificationCompat.Builder(appCtx, DownloadForegroundService.CHANNEL_COMPLETE)
                .setSmallIcon(android.R.drawable.stat_sys_download_done)
                .setColor(0xFFE78A4E.toInt())
                .setContentTitle(title)
                .setContentText(body)
                .setStyle(NotificationCompat.BigTextStyle().bigText(body))
                .setAutoCancel(true)
                .setPriority(NotificationCompat.PRIORITY_DEFAULT)
                .setContentIntent(pendingIntent)
                .build()

            val nm = appCtx.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
            nm.notify(completedNotifId.incrementAndGet(), notification)
        } catch (_: Exception) {
        }
    }

    private fun buildOpenFilePendingIntent(context: Context, filePath: String): PendingIntent {
        val pendingFlags = PendingIntent.FLAG_UPDATE_CURRENT or
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) PendingIntent.FLAG_IMMUTABLE else 0
        try {
            val file = File(filePath)
            if (file.exists()) {
                val uri = FileProvider.getUriForFile(
                    context,
                    "${context.packageName}.fileprovider",
                    file
                )
                val viewIntent = Intent(Intent.ACTION_VIEW).apply {
                    setDataAndType(uri, guessMimeType(filePath))
                    addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                return PendingIntent.getActivity(context, filePath.hashCode(), viewIntent, pendingFlags)
            }
        } catch (_: Exception) {
        }
        val appIntent = Intent(context, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        return PendingIntent.getActivity(context, 0, appIntent, pendingFlags)
    }

    @JvmStatic
    fun openFile(context: Context, path: String): String {
        return try {
            val file = File(path)
            if (!file.exists()) {
                return "File not found: ${file.name}"
            }
            if (path.lowercase().endsWith(".apk")) {
                val res = installApk(context, path)
                return when {
                    res.startsWith("PERM:") -> res.removePrefix("PERM:")
                    res.startsWith("ERR:") -> res.removePrefix("ERR:")
                    else -> ""
                }
            }
            val shareableFile = try {
                FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", file)
                file
            } catch (_: IllegalArgumentException) {
                val cacheUpdates = File(context.cacheDir, "updates").apply { mkdirs() }
                cacheUpdates.listFiles()?.forEach { old ->
                    if (old.isFile && old.name != file.name) old.delete()
                }
                val staged = File(cacheUpdates, file.name)
                if (!staged.exists() || staged.length() != file.length()) {
                    file.copyTo(staged, overwrite = true)
                }
                staged
            }
            val uri = FileProvider.getUriForFile(
                context,
                "${context.packageName}.fileprovider",
                shareableFile
            )
            val mime = guessMimeType(path)
            val viewIntent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, mime)
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            val chooser = Intent.createChooser(viewIntent, "Open with").apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            (currentActivity?.get() ?: context).startActivity(chooser)
            ""
        } catch (e: Exception) {
            "Could not open file: ${e.message ?: e.javaClass.simpleName}"
        }
    }

    @JvmStatic
    fun revealFolder(context: Context, path: String): String {
        val host = currentActivity?.get() ?: context
        // 1. Try opening DocumentsUI directly to Download/DebridRelay on Android 8+
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            try {
                val docUri = Uri.parse(
                    "content://com.android.externalstorage.documents/document/primary%3ADownload%2FDebridRelay"
                )
                val intent = Intent(Intent.ACTION_VIEW).apply {
                    setDataAndType(docUri, DocumentsContract.Document.MIME_TYPE_DIR)
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                host.startActivity(intent)
                return ""
            } catch (_: Exception) {
            }
        }
        // 2. Fallback: Android system Downloads app
        try {
            val dlIntent = Intent("android.intent.action.VIEW_DOWNLOADS").apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            host.startActivity(dlIntent)
            return ""
        } catch (_: Exception) {
        }
        return "Saved in: ${File(path).parent ?: path}"
    }

    /**
     * Launches Android's native package installer for a downloaded update `.apk`.
     * Uses a direct ACTION_VIEW intent (never `createChooser`) and opens Android's
     * "Install unknown apps" toggle if permission isn't granted yet.
     */
    @JvmStatic
    fun installApk(context: Context, path: String): String {
        val host = currentActivity?.get() ?: context
        return try {
            val file = File(path)
            if (!file.exists()) {
                return "ERR:Update APK not found: ${file.name}"
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !context.packageManager.canRequestPackageInstalls()) {
                try {
                    val permIntent = Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES).apply {
                        data = Uri.parse("package:${context.packageName}")
                        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    }
                    host.startActivity(permIntent)
                } catch (_: Exception) {
                }
                return "PERM:Allow 'Install unknown apps' for DebridRelay, then tap Install Update again."
            }
            val shareableFile = try {
                FileProvider.getUriForFile(context, "${context.packageName}.fileprovider", file)
                file
            } catch (_: IllegalArgumentException) {
                val cacheUpdates = File(context.cacheDir, "updates").apply { mkdirs() }
                cacheUpdates.listFiles()?.forEach { old ->
                    if (old.isFile && old.name != file.name) old.delete()
                }
                val staged = File(cacheUpdates, file.name)
                if (!staged.exists() || staged.length() != file.length()) {
                    file.copyTo(staged, overwrite = true)
                }
                staged
            }
            val uri = FileProvider.getUriForFile(
                context,
                "${context.packageName}.fileprovider",
                shareableFile
            )
            val intent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(uri, "application/vnd.android.package-archive")
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            host.startActivity(intent)
            ""
        } catch (e: Exception) {
            "ERR:Could not launch installer: ${e.message ?: e.javaClass.simpleName}"
        }
    }

    @JvmStatic
    fun streamUrl(context: Context, url: String): String {
        return streamUrlWithTitle(context, url, "")
    }

    @JvmStatic
    fun streamUrlWithTitle(context: Context, url: String, title: String): String {
        val host = currentActivity?.get() ?: context
        return try {
            val intent = Intent(Intent.ACTION_VIEW).apply {
                setDataAndType(Uri.parse(url), "video/*")
                if (title.isNotBlank()) {
                    putExtra("title", title)
                    putExtra(Intent.EXTRA_TITLE, title)
                }
            }
            val chooser = Intent.createChooser(intent, "Stream with").apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            host.startActivity(chooser)
            ""
        } catch (_: Exception) {
            try {
                val fallback = Intent(Intent.ACTION_VIEW, Uri.parse(url)).apply {
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                }
                host.startActivity(fallback)
                ""
            } catch (e: Exception) {
                "Could not launch player: ${e.message}"
            }
        }
    }

    @JvmStatic
    fun copyToClipboard(context: Context, text: String): String {
        val err = AtomicReference("")
        val latch = CountDownLatch(1)
        val writer = Runnable {
            try {
                val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                    ?: throw IllegalStateException("Clipboard service unavailable")
                cm.setPrimaryClip(ClipData.newPlainText("DebridRelay", text))
            } catch (e: Exception) {
                err.set(e.message ?: "Clipboard copy failed")
            } finally {
                latch.countDown()
            }
        }
        if (Looper.myLooper() == Looper.getMainLooper()) {
            writer.run()
        } else {
            Handler(Looper.getMainLooper()).post(writer)
            latch.await(1500, TimeUnit.MILLISECONDS)
        }
        return err.get()
    }

    @JvmStatic
    fun shareText(context: Context, title: String, text: String): String {
        val host = currentActivity?.get() ?: context
        return try {
            val send = Intent(Intent.ACTION_SEND).apply {
                type = "text/plain"
                putExtra(Intent.EXTRA_SUBJECT, title)
                putExtra(Intent.EXTRA_TEXT, text)
            }
            val chooser = Intent.createChooser(send, title.ifBlank { "Share" }).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            host.startActivity(chooser)
            ""
        } catch (e: Exception) {
            "Could not share: ${e.message ?: e.javaClass.simpleName}"
        }
    }

    fun handleIncomingIntent(context: Context, intent: Intent?): Boolean {
        if (intent == null || intent.action != Intent.ACTION_VIEW) return false
        val uri = intent.data ?: return false
        val scheme = uri.scheme?.lowercase() ?: ""
        if (scheme == "magnet") {
            val obj = JSONObject().apply {
                put("kind", "magnet")
                put("value", uri.toString())
                put("file_name", JSONObject.NULL)
                put("data_base64", JSONObject.NULL)
            }
            pendingIntakes.add(obj)
            return true
        }
        if (scheme == "content" || scheme == "file") {
            val name = queryDisplayName(context, uri)
                ?: uri.lastPathSegment?.substringAfterLast('/')
                ?: "file.torrent"
            val mime = context.contentResolver.getType(uri)?.lowercase() ?: ""
            if (!name.lowercase().endsWith(".torrent") && mime != "application/x-bittorrent") {
                return false
            }
            return try {
                val bytes = context.contentResolver.openInputStream(uri)?.use { it.readBytes() }
                    ?: return false
                if (bytes.isEmpty() || bytes.size > 20 * 1024 * 1024) return false
                val obj = JSONObject().apply {
                    put("kind", "torrent")
                    put("value", uri.toString())
                    put("file_name", if (name.lowercase().endsWith(".torrent")) name else "$name.torrent")
                    put("data_base64", Base64.encodeToString(bytes, Base64.NO_WRAP))
                }
                pendingIntakes.add(obj)
                true
            } catch (_: Exception) {
                false
            }
        }
        return false
    }

    private fun queryDisplayName(context: Context, uri: Uri): String? {
        if (uri.scheme == "file") return uri.lastPathSegment
        return try {
            context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
                ?.use { c -> if (c.moveToFirst()) c.getString(0) else null }
        } catch (_: Exception) {
            null
        }
    }

    @JvmStatic
    fun takePendingIntakesJson(context: Context): String {
        val arr = JSONArray()
        val snapshot = ArrayList(pendingIntakes)
        pendingIntakes.removeAll(snapshot.toSet())
        for (item in snapshot) {
            arr.put(item)
        }
        return arr.toString()
    }

    @JvmStatic
    fun readClipboardText(context: Context, onlyIfChanged: Boolean): String? {
        val result = AtomicReference<String?>(null)
        val latch = CountDownLatch(1)

        val reader = Runnable {
            try {
                val cm = context.getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager
                if (cm != null && cm.hasPrimaryClip()) {
                    val desc = cm.primaryClipDescription
                    if (onlyIfChanged && Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && desc != null) {
                        val ts = desc.timestamp
                        if (ts > 0) {
                            val prev = lastClipTimestamp.get()
                            if (prev == ts) {
                                // Unchanged clipboard — skip getPrimaryClip() so Android 12+ / Samsung One UI
                                // NEVER spams "DebridRelay pasted from your clipboard" toasts!
                                return@Runnable
                            }
                            lastClipTimestamp.set(ts)
                        }
                    }
                    val clip = cm.primaryClip
                    if (clip != null && clip.itemCount > 0) {
                        val text = clip.getItemAt(0)?.coerceToText(context)?.toString()?.trim()
                        if (!text.isNullOrEmpty()) {
                            result.set(text)
                        }
                    }
                }
            } catch (_: Exception) {
            } finally {
                latch.countDown()
            }
        }

        if (Looper.myLooper() == Looper.getMainLooper()) {
            reader.run()
        } else {
            Handler(Looper.getMainLooper()).post(reader)
            latch.await(1200, TimeUnit.MILLISECONDS)
        }
        return result.get()
    }

    @JvmStatic
    fun setOledTheme(context: Context, isOled: Boolean) {
        val act = currentActivity?.get() ?: return
        act.runOnUiThread {
            act.applyThemeBars(isOled)
        }
    }

    private val pythonInitLock = Any()

    private fun ensurePython(context: Context): Python {
        synchronized(pythonInitLock) {
            if (!Python.isStarted()) {
                Python.start(AndroidPlatform(context.applicationContext))
            }
        }
        return Python.getInstance()
    }

    @JvmStatic
    fun getPythonVersion(context: Context): String {
        return try {
            val py = ensurePython(context)
            val host = py.getModule("dbx_plugin_host")
            host.callAttr("get_version").toString()
        } catch (_: Exception) {
            ""
        }
    }

    @JvmStatic
    fun inspectPythonPlugin(context: Context, pluginPath: String): String {
        return try {
            val py = ensurePython(context)
            val host = py.getModule("dbx_plugin_host")
            host.callAttr("inspect_plugin", pluginPath).toString()
        } catch (e: Exception) {
            JSONObject().apply {
                put("ok", false)
                put("error", e.message ?: e.javaClass.simpleName)
            }.toString()
        }
    }

    @JvmStatic
    fun runPythonPluginSearch(
        context: Context,
        pluginPath: String,
        query: String,
        category: String
    ): String {
        return try {
            val py = ensurePython(context)
            val host = py.getModule("dbx_plugin_host")
            host.callAttr("run_search", pluginPath, query, category).toString()
        } catch (e: Exception) {
            JSONObject().apply {
                put("ok", false)
                put("error", e.message ?: e.javaClass.simpleName)
            }.toString()
        }
    }

    fun guessMimeType(path: String): String {
        val ext = path.substringAfterLast('.', "").lowercase()
        return when (ext) {
            "mkv" -> "video/x-matroska"
            "mp4", "m4v" -> "video/mp4"
            "avi" -> "video/x-msvideo"
            "mov" -> "video/quicktime"
            "webm" -> "video/webm"
            "ts", "m2ts" -> "video/mp2t"
            "wmv" -> "video/x-ms-wmv"
            "flv" -> "video/x-flv"
            "srt" -> "application/x-subrip"
            "ass", "ssa" -> "text/x-ssa"
            "vtt" -> "text/vtt"
            "mp3" -> "audio/mpeg"
            "flac" -> "audio/flac"
            "zip" -> "application/zip"
            "rar" -> "application/vnd.rar"
            "7z" -> "application/x-7z-compressed"
            "apk" -> "application/vnd.android.package-archive"
            "pdf" -> "application/pdf"
            "epub" -> "application/epub+zip"
            else -> MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext) ?: "*/*"
        }
    }
}
