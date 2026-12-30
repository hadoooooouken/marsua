package ua.marsua.app.service

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import androidx.core.app.NotificationCompat
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.launch
import ua.marsua.app.MainActivity
import ua.marsua.app.MarsuaApplication
import ua.marsua.app.R
import ua.marsua.app.data.MarsuaUiState
import ua.marsua.app.data.normalizeZero
import ua.marsua.app.data.normalizeZeroTenths
import ua.marsua.app.data.sanitizeDodMin
import ua.marsua.app.data.usableSocPct
import ua.marsua.app.i18n.Strings
import java.util.Locale
import kotlin.math.roundToLong

private data class NotifContent(
    val title: String,
    val body: String,
    val refreshLabel: String,
)

class MonitorService : Service() {
    private val serviceScope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private var foregroundStarted = false

    override fun onCreate() {
        super.onCreate()
        createChannel()
        val repo = (application as MarsuaApplication).repository
        if (!ensureForeground(buildNotifContent(repo.state.value))) {
            stopSelf()
            return
        }
        repo.setServiceRunning(true)

        serviceScope.launch {
            repo.state
                .map { buildNotifContent(it) }
                .distinctUntilChanged()
                .collect { content ->
                    val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
                    nm.notify(NOTIF_ID, buildNotification(content))
                }
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val repo = (application as MarsuaApplication).repository
        when (intent?.action) {
            ACTION_REFRESH -> repo.refreshNow()
            ACTION_STOP -> {
                stopSelf()
                return START_NOT_STICKY
            }
        }
        if (!repo.state.value.config.backgroundMonitor) {
            stopSelf()
            return START_NOT_STICKY
        }
        if (!foregroundStarted && !ensureForeground(buildNotifContent(repo.state.value))) {
            stopSelf()
            return START_NOT_STICKY
        }
        return START_STICKY
    }

    override fun onTimeout(startId: Int, fgsType: Int) {
        stopSelf()
    }

    override fun onDestroy() {
        (application as MarsuaApplication).repository.setServiceRunning(false)
        serviceScope.cancel()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun ensureForeground(content: NotifContent): Boolean {
        val notif = buildNotification(content)
        return try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
                startForeground(NOTIF_ID, notif, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
            } else {
                startForeground(NOTIF_ID, notif)
            }
            foregroundStarted = true
            true
        } catch (_: Exception) {
            false
        }
    }

    private fun createChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val s = Strings.tr((application as MarsuaApplication).repository.state.value.config.language)
            val channel = NotificationChannel(
                CHANNEL_ID,
                s.notifChannelName,
                NotificationManager.IMPORTANCE_LOW,
            ).apply {
                description = s.notifChannelDesc
                setShowBadge(false)
            }
            val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
            nm.createNotificationChannel(channel)
        }
    }

    private fun buildNotifContent(state: MarsuaUiState): NotifContent {
        val cfg = state.config
        val lang = cfg.language
        val s = Strings.tr(lang)
        val snap = state.snapshot

        val dodMin = sanitizeDodMin(cfg.dodMinPct)
        val rawSoc = snap.soc()
        val soc = if (cfg.showUsableSoc && dodMin > 0 && rawSoc != null) {
            usableSocPct(rawSoc, dodMin)
        } else {
            rawSoc
        }

        val title: String
        val body: String
        when {
            snap.online -> {
                val socStr = soc?.roundToLong()?.toString() ?: "—"
                val modeStr = snap.modeDisplayLabel(lang) ?: "—"
                val bkpStr = snap.offgridW()?.let { normalizeZero(it).roundToLong().toString() } ?: "—"
                val tempStr = snap.bat?.batTemp?.let { "%.1f".format(Locale.US, normalizeZeroTenths(it)) } ?: "—"
                title = Strings.notifTitleOnline(lang, socStr, modeStr)
                body = Strings.notifBodyOnline(lang, bkpStr, tempStr)
            }

            snap.tsMillis == null -> {
                title = "marsua"
                body = "${s.notifConnecting} (${cfg.ip}:${cfg.port})"
            }

            else -> {
                title = "marsua"
                body = Strings.notifOffline(lang, cfg.ip, cfg.port)
            }
        }
        return NotifContent(title = title, body = body, refreshLabel = s.notifRefresh)
    }

    private fun buildNotification(content: NotifContent): Notification {
        val openIntent = Intent(this, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP
        }
        val openPi = PendingIntent.getActivity(
            this,
            0,
            openIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

        val refreshIntent = Intent(this, MonitorService::class.java).apply {
            action = ACTION_REFRESH
        }
        val refreshPi = PendingIntent.getForegroundService(
            this,
            1,
            refreshIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )

        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_stat_battery)
            .setContentTitle(content.title)
            .setContentText(content.body)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setContentIntent(openPi)
            .setColor(0xFF10B981.toInt())
            .addAction(0, content.refreshLabel, refreshPi)
            .build()
    }

    companion object {
        private const val CHANNEL_ID = "marsua_monitor"
        private const val NOTIF_ID = 1001
        const val ACTION_REFRESH = "ua.marsua.app.action.REFRESH"
        const val ACTION_STOP = "ua.marsua.app.action.STOP"

        fun start(context: Context): Boolean = runCatching {
            val intent = Intent(context, MonitorService::class.java)
            ContextCompat.startForegroundService(context, intent)
        }.isSuccess

        fun stop(context: Context) {
            runCatching { context.stopService(Intent(context, MonitorService::class.java)) }
        }
    }
}
