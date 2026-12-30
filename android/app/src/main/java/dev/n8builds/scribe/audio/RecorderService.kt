package dev.n8builds.scribe.audio

import android.Manifest
import android.annotation.SuppressLint
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.media.AudioFormat
import android.media.AudioRecord
import android.media.MediaRecorder
import android.os.Build
import android.os.IBinder
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import dev.n8builds.scribe.MainActivity
import dev.n8builds.scribe.R
import dev.n8builds.scribe.ScribeApp
import java.io.File
import java.io.IOException
import kotlin.concurrent.thread
import kotlin.math.abs
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow

sealed interface Recording {
    data object Idle : Recording
    data class Running(val seconds: Int) : Recording

    /** Stopped, with [problem] in plain words when something was wrong. What was recorded is kept either way. */
    data class Stopped(val problem: String?) : Recording
}

/**
 * Records the microphone into a file in the app's own folder, also with the screen off or another app in front.
 *
 * Android allows that only to a foreground service of the microphone type, which must be started while the app
 * is on the screen and shows a notification for as long as it records. The sound goes to the disk as it is
 * spoken ([WavWriter]).
 */
class RecorderService : Service() {
    @Volatile
    private var stopping = false
    private var recorder: Thread? = null
    private var lastStart = 0

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        lastStart = startId
        if (intent?.action == ACTION_STOP) {
            if (recorder == null) stopSelf(startId) else stopping = true
            return START_NOT_STICKY
        }
        // Android gives a started foreground service only seconds to show its notification.
        if (recorder == null && goForeground()) {
            stopping = false
            state.value = Recording.Running(0)
            recorder = thread(name = "recorder") {
                val problem = record((application as ScribeApp).clips.newRecording())
                mainExecutor.execute { finished(problem) }
            }
        }
        return START_NOT_STICKY
    }

    private fun finished(problem: String?) {
        recorder = null
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        // With the number, so that a recording asked for in the meantime keeps the service.
        stopSelf(lastStart)
        state.value = Recording.Stopped(problem)
    }

    private fun goForeground(): Boolean = try {
        // The microphone type exists from Android 11; Android 10 takes the one in the manifest.
        val type = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE else 0
        ServiceCompat.startForeground(this, NOTIFICATION_ID, notification(), type)
        true
    } catch (e: RuntimeException) {
        // IllegalStateException when the app is not on the screen, SecurityException without the permission.
        Log.w(TAG, "Android did not allow the recording", e)
        state.value = Recording.Stopped("Android did not allow the recording. Open Scribe and try again.")
        stopSelf()
        false
    }

    /** Records until [stopping]. Returns what went wrong, in plain words, or null. */
    @SuppressLint("MissingPermission") // Checked in start(); without it AudioRecord fails and says so here.
    private fun record(file: File): String? {
        val smallest = AudioRecord.getMinBufferSize(SAMPLE_RATE, AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT)
        val microphone = try {
            AudioRecord(
                // Meant for speech recognition: no effects that are made for phone calls.
                MediaRecorder.AudioSource.VOICE_RECOGNITION,
                SAMPLE_RATE,
                AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT,
                maxOf(smallest, SAMPLE_RATE * 2),
            )
        } catch (e: IllegalArgumentException) {
            Log.w(TAG, "No microphone", e)
            return "This phone does not record in the way the speech models need."
        }
        try {
            if (microphone.state != AudioRecord.STATE_INITIALIZED) return "The microphone could not be opened."
            microphone.startRecording()
            var loudest = 0
            WavWriter(file).use { wav ->
                val buffer = ShortArray(SAMPLE_RATE / 10)
                while (!stopping) {
                    val read = microphone.read(buffer, 0, buffer.size)
                    if (read < 0) return "The microphone stopped (error $read)."
                    wav.write(buffer, read)
                    for (i in 0 until read) loudest = maxOf(loudest, abs(buffer[i].toInt()))
                    state.value = Recording.Running((wav.samples / SAMPLE_RATE).toInt())
                }
            }
            // Android gives an app silence, not an error, while another app has the microphone.
            return if (loudest == 0) "The recording is silent. Is another app using the microphone?" else null
        } catch (e: IllegalStateException) {
            Log.w(TAG, "The microphone did not start", e)
            return "The microphone could not be started."
        } catch (e: IOException) {
            Log.w(TAG, "The recording could not be saved", e)
            return "The recording could not be saved. Is the phone full?"
        } finally {
            microphone.release()
        }
    }

    private fun notification(): Notification {
        getSystemService(NotificationManager::class.java).createNotificationChannel(
            NotificationChannel(CHANNEL, getString(R.string.recording_channel), NotificationManager.IMPORTANCE_LOW),
        )
        val open = PendingIntent.getActivity(
            this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE,
        )
        val stop = PendingIntent.getService(
            this, 1, Intent(this, RecorderService::class.java).setAction(ACTION_STOP), PendingIntent.FLAG_IMMUTABLE,
        )
        return NotificationCompat.Builder(this, CHANNEL)
            .setSmallIcon(R.drawable.ic_microphone)
            .setContentTitle(getString(R.string.recording_title))
            .setContentText(getString(R.string.recording_text))
            .setContentIntent(open)
            .setOngoing(true)
            .setUsesChronometer(true)
            .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
            .addAction(0, getString(R.string.recording_stop), stop)
            .build()
    }

    override fun onDestroy() {
        stopping = true
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    companion object {
        private const val TAG = "RecorderService"
        private const val CHANNEL = "recording"
        private const val NOTIFICATION_ID = 1
        private const val ACTION_STOP = "dev.n8builds.scribe.STOP_RECORDING"

        private val state = MutableStateFlow<Recording>(Recording.Idle)
        val recording: StateFlow<Recording> = state.asStateFlow()

        /** Call while the app is on the screen, with the microphone permission. */
        fun start(context: Context) {
            if (ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
                state.value = Recording.Stopped("Scribe needs the microphone permission to record.")
                return
            }
            ContextCompat.startForegroundService(context, Intent(context, RecorderService::class.java))
        }

        fun stop(context: Context) {
            context.startService(Intent(context, RecorderService::class.java).setAction(ACTION_STOP))
        }
    }
}
