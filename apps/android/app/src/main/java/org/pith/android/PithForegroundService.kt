package org.pith.android

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Intent
import android.os.IBinder

class PithForegroundService : Service() {
    override fun onCreate() {
        super.onCreate()
        PithStore.init(this)
        val channel = NotificationChannel(
            CHANNEL_ID,
            "Pith Local AI Runtime",
            NotificationManager.IMPORTANCE_LOW
        )
        getSystemService(NotificationManager::class.java)?.createNotificationChannel(channel)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            PithLocalServer.stop()
            stopSelf()
            return START_NOT_STICKY
        }

        val s = PithStore.settings
        val startRes = PithLocalServer.start(s.bindHost, s.port, s.lanEnabled)
        val text = if (startRes.isSuccess) {
            "Listening on ${PithLocalServer.baseUrl()} (LAN-Only)"
        } else {
            "Bind blocked: ${startRes.exceptionOrNull()?.message ?: "error"}"
        }

        val openIntent = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE
        )
        val stopIntent = PendingIntent.getService(
            this, 1,
            Intent(this, PithForegroundService::class.java).apply { action = ACTION_STOP },
            PendingIntent.FLAG_IMMUTABLE
        )

        val notification = Notification.Builder(this, CHANNEL_ID)
            .setContentTitle("Pith LAN-Only Runtime")
            .setContentText(text)
            .setSmallIcon(R.drawable.ic_notification)
            .setContentIntent(openIntent)
            .addAction(Notification.Action.Builder(null, "Stop", stopIntent).build())
            .setOngoing(true)
            .build()

        startForeground(NOTIFICATION_ID, notification)
        return START_STICKY
    }

    override fun onDestroy() {
        PithLocalServer.stop()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    companion object {
        const val CHANNEL_ID = "pith_runtime_channel"
        const val NOTIFICATION_ID = 1001
        const val ACTION_STOP = "org.pith.android.STOP"
    }
}
