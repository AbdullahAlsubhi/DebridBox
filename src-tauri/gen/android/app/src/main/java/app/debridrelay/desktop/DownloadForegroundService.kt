package app.debridrelay.desktop

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.wifi.WifiManager
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import androidx.core.app.NotificationCompat

class DownloadForegroundService : Service() {

    companion object {
        const val CHANNEL_DOWNLOADS = "debridrelay_downloads"
        const val CHANNEL_COMPLETE = "debridrelay_complete"
        const val NOTIFICATION_ID = 4101

        const val ACTION_UPDATE = "app.debridrelay.desktop.action.UPDATE_DOWNLOAD"
        const val ACTION_STOP = "app.debridrelay.desktop.action.STOP_DOWNLOAD"

        const val EXTRA_TITLE = "extra_title"
        const val EXTRA_SUBTITLE = "extra_subtitle"
        const val EXTRA_PROGRESS = "extra_progress"

        @Volatile
        private var isRunning = false

        fun ensureChannels(context: Context) {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                val nm = context.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
                if (nm.getNotificationChannel(CHANNEL_DOWNLOADS) == null) {
                    val dlChannel = NotificationChannel(
                        CHANNEL_DOWNLOADS,
                        "Active Downloads",
                        NotificationManager.IMPORTANCE_LOW
                    ).apply {
                        description = "Live progress and speed while downloading files in the background"
                        setShowBadge(false)
                        enableVibration(false)
                        setSound(null, null)
                    }
                    nm.createNotificationChannel(dlChannel)
                }
                if (nm.getNotificationChannel(CHANNEL_COMPLETE) == null) {
                    val doneChannel = NotificationChannel(
                        CHANNEL_COMPLETE,
                        "Completed Downloads",
                        NotificationManager.IMPORTANCE_DEFAULT
                    ).apply {
                        description = "Notifications when downloads finish"
                    }
                    nm.createNotificationChannel(doneChannel)
                }
            }
        }

        fun update(context: Context, activeCount: Int, title: String, subtitle: String, progressPct: Int) {
            val appCtx = context.applicationContext
            ensureChannels(appCtx)

            if (activeCount <= 0) {
                if (isRunning) {
                    try {
                        val stopIntent = Intent(appCtx, DownloadForegroundService::class.java).apply {
                            action = ACTION_STOP
                        }
                        appCtx.startService(stopIntent)
                    } catch (_: Exception) {
                        try {
                            appCtx.stopService(Intent(appCtx, DownloadForegroundService::class.java))
                        } catch (_: Exception) {
                        }
                    }
                }
                return
            }

            val intent = Intent(appCtx, DownloadForegroundService::class.java).apply {
                action = ACTION_UPDATE
                putExtra(EXTRA_TITLE, title)
                putExtra(EXTRA_SUBTITLE, subtitle)
                putExtra(EXTRA_PROGRESS, progressPct)
            }

            try {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !isRunning) {
                    appCtx.startForegroundService(intent)
                } else {
                    appCtx.startService(intent)
                }
            } catch (_: Exception) {
                // On Android 12+, if app was backgrounded before service started, degrade gracefully
                // by updating the notification directly if permission allows.
                try {
                    val nm = appCtx.getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
                    nm.notify(NOTIFICATION_ID, buildNotification(appCtx, title, subtitle, progressPct))
                } catch (_: Exception) {
                }
            }
        }

        fun buildNotification(
            context: Context,
            title: String,
            subtitle: String,
            progressPct: Int
        ): Notification {
            val openIntent = Intent(context, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
            }
            val pendingFlags = PendingIntent.FLAG_UPDATE_CURRENT or
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) PendingIntent.FLAG_IMMUTABLE else 0
            val contentPending = PendingIntent.getActivity(context, 0, openIntent, pendingFlags)

            val builder = NotificationCompat.Builder(context, CHANNEL_DOWNLOADS)
                .setSmallIcon(android.R.drawable.stat_sys_download)
                .setColor(0xFFE78A4E.toInt())
                .setContentTitle(title.ifBlank { "DebridRelay Downloading" })
                .setContentText(subtitle)
                .setStyle(NotificationCompat.BigTextStyle().bigText(subtitle))
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setSilent(true)
                .setCategory(NotificationCompat.CATEGORY_PROGRESS)
                .setPriority(NotificationCompat.PRIORITY_LOW)
                .setContentIntent(contentPending)

            if (progressPct in 0..100) {
                builder.setProgress(100, progressPct, false)
            } else {
                builder.setProgress(0, 0, true)
            }

            return builder.build()
        }
    }

    private var wakeLock: PowerManager.WakeLock? = null
    private var wifiLock: WifiManager.WifiLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        ensureChannels(this)

        if (intent?.action == ACTION_STOP) {
            stopAndRelease()
            return START_NOT_STICKY
        }

        val title = intent?.getStringExtra(EXTRA_TITLE) ?: "DebridRelay Downloading"
        val subtitle = intent?.getStringExtra(EXTRA_SUBTITLE) ?: "Active download..."
        val progress = intent?.getIntExtra(EXTRA_PROGRESS, -1) ?: -1

        val notification = buildNotification(this, title, subtitle, progress)

        if (!isRunning) {
            acquireLocks()
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                startForeground(
                    NOTIFICATION_ID,
                    notification,
                    ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC
                )
            } else {
                startForeground(NOTIFICATION_ID, notification)
            }
            isRunning = true
        } else {
            val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
            nm.notify(NOTIFICATION_ID, notification)
        }

        return START_NOT_STICKY
    }

    private fun acquireLocks() {
        try {
            if (wakeLock == null) {
                val pm = getSystemService(Context.POWER_SERVICE) as PowerManager
                wakeLock = pm.newWakeLock(
                    PowerManager.PARTIAL_WAKE_LOCK,
                    "DebridRelay::DownloadWakeLock"
                ).apply {
                    setReferenceCounted(false)
                    // 4-hour safety cap so WakeLock can never leak forever on an unexpected crash
                    acquire(4L * 60L * 60L * 1000L)
                }
            }
        } catch (_: Exception) {
        }

        try {
            if (wifiLock == null) {
                val wm = applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
                @Suppress("DEPRECATION")
                val mode = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    WifiManager.WIFI_MODE_FULL_LOW_LATENCY
                } else {
                    WifiManager.WIFI_MODE_FULL_HIGH_PERF
                }
                wifiLock = wm.createWifiLock(mode, "DebridRelay::DownloadWifiLock").apply {
                    setReferenceCounted(false)
                    acquire()
                }
            }
        } catch (_: Exception) {
        }
    }

    private fun releaseLocks() {
        try {
            wakeLock?.let { if (it.isHeld) it.release() }
        } catch (_: Exception) {
        }
        wakeLock = null

        try {
            wifiLock?.let { if (it.isHeld) it.release() }
        } catch (_: Exception) {
        }
        wifiLock = null
    }

    private fun stopAndRelease() {
        isRunning = false
        releaseLocks()
        try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
                stopForeground(STOP_FOREGROUND_REMOVE)
            } else {
                @Suppress("DEPRECATION")
                stopForeground(true)
            }
        } catch (_: Exception) {
        }
        stopSelf()
    }

    override fun onDestroy() {
        isRunning = false
        releaseLocks()
        super.onDestroy()
    }
}
