package academy.rawkode.dern

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import academy.rawkode.dern.platform.R

/**
 * Short-lived foreground service (`shortService`) active only while the user
 * completes an ATProto OAuth flow in an external browser / authenticator app.
 *
 * Prevents Android 14+ Cached App Freezer from freezing Dern's process and
 * pausing Tokio's `127.0.0.1` loopback OAuth callback listener while the
 * browser is in the foreground.
 */
class OAuthKeepAliveService : Service() {

    @Volatile
    private var promoted = false

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        synchronized(lock) {
            instance = this
        }
        ensureNotificationChannel()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        // Every startForegroundService() dispatch MUST promote to foreground
        // first before checking whether a concurrent stop() cancelled it, so we
        // never hit ForegroundServiceDidNotStartInTimeException.
        promoteToForeground()

        val shouldStop = synchronized(lock) {
            !wanted || intent?.action == ACTION_STOP
        }
        if (shouldStop) {
            stopGracefully(startId)
        }
        return START_NOT_STICKY
    }

    @Suppress("OVERRIDE_DEPRECATION")
    override fun onTimeout(startId: Int) {
        synchronized(lock) {
            wanted = false
        }
        stopGracefully(startId)
    }

    override fun onTimeout(startId: Int, fgsType: Int) {
        synchronized(lock) {
            wanted = false
        }
        stopGracefully(startId)
    }

    override fun onDestroy() {
        promoted = false
        synchronized(lock) {
            if (instance === this) {
                instance = null
            }
        }
        super.onDestroy()
    }

    private fun promoteToForeground() {
        ensureNotificationChannel()
        val launchIntent = Intent().setClassName(this, MAIN_ACTIVITY_CLASS).apply {
            addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP or Intent.FLAG_ACTIVITY_CLEAR_TOP)
        }
        val contentIntent = PendingIntent.getActivity(
            this,
            0,
            launchIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val notification = NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_autofill_key)
            .setContentTitle("Dern sign-in in progress")
            .setContentText("Waiting for browser authorisation to return to Dern.")
            .setContentIntent(contentIntent)
            .setOngoing(true)
            .setSilent(true)
            .setPriority(NotificationCompat.PRIORITY_LOW)
            .setCategory(NotificationCompat.CATEGORY_PROGRESS)
            .build()

        val foregroundType = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            ServiceInfo.FOREGROUND_SERVICE_TYPE_SHORT_SERVICE
        } else {
            0
        }
        ServiceCompat.startForeground(this, NOTIFICATION_ID, notification, foregroundType)
        promoted = true
    }

    private fun stopGracefully(startId: Int? = null) {
        if (!promoted) {
            return
        }
        promoted = false
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        if (startId != null) {
            stopSelf(startId)
        } else {
            stopSelf()
        }
    }

    private fun ensureNotificationChannel() {
        val nm = getSystemService(NotificationManager::class.java) ?: return
        if (nm.getNotificationChannel(CHANNEL_ID) == null) {
            val channel = NotificationChannel(
                CHANNEL_ID,
                "Sign-in session",
                NotificationManager.IMPORTANCE_LOW,
            ).apply {
                description = "Keeps Dern ready to receive browser sign-in redirects."
                setShowBadge(false)
                setSound(null, null)
            }
            nm.createNotificationChannel(channel)
        }
    }

    companion object {
        private const val CHANNEL_ID = "dern_oauth_keepalive"
        private const val NOTIFICATION_ID = 4201
        private const val ACTION_STOP = "academy.rawkode.dern.action.STOP_OAUTH_KEEPALIVE"

        private val lock = Any()
        private val mainHandler = Handler(Looper.getMainLooper())

        @Volatile
        private var wanted = false

        @Volatile
        private var instance: OAuthKeepAliveService? = null

        fun start(context: Context) {
            val appContext = context.applicationContext
            synchronized(lock) {
                wanted = true
            }
            val intent = Intent(appContext, OAuthKeepAliveService::class.java)
            runCatching {
                ContextCompat.startForegroundService(appContext, intent)
            }.onFailure {
                synchronized(lock) {
                    if (instance == null) {
                        wanted = false
                    }
                }
            }
        }

        fun stop(context: Context) {
            val current = synchronized(lock) {
                wanted = false
                instance
            } ?: return

            if (Looper.myLooper() == Looper.getMainLooper()) {
                val stillUnwanted = synchronized(lock) { !wanted }
                if (stillUnwanted) {
                    current.stopGracefully()
                }
            } else {
                mainHandler.post {
                    val active = synchronized(lock) {
                        if (!wanted) instance else null
                    }
                    active?.stopGracefully()
                }
            }
        }

        fun forceStop(context: Context) {
            stop(context)
        }
    }
}
