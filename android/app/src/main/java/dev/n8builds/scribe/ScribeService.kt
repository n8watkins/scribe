package dev.n8builds.scribe

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.pm.ServiceInfo
import android.database.SQLException
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.os.SystemClock
import android.util.Log
import androidx.annotation.RequiresApi
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import dev.n8builds.scribe.audio.Heard
import dev.n8builds.scribe.audio.Microphone
import dev.n8builds.scribe.audio.Recording
import dev.n8builds.scribe.audio.SAMPLE_RATE
import dev.n8builds.scribe.models.Downloads
import dev.n8builds.scribe.models.SPEECH_MODELS
import dev.n8builds.scribe.models.SpeechModel
import dev.n8builds.scribe.notes.Kind
import dev.n8builds.scribe.notes.newEntryId
import dev.n8builds.scribe.widget.RecordWidget
import java.io.IOException
import kotlin.concurrent.thread
import kotlin.math.max
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/**
 * Everything the app does while it need not be on the screen: recording, writing notes down, downloading a model.
 *
 * It is one service and not three because of Android's rules. A service may only go to the foreground right after
 * the owner did something in the app, the widget or the notification. When a recording stops, this service is there
 * already, and goes on to write the note as the same one, with another type:
 *
 * - `microphone` while it records. A tap on the widget allows that, and without this type Android 11 and later
 *   give an app in the background silence.
 * - `dataSync` while it writes or downloads, which Android's documentation names for working on local files. From
 *   Android 15 on it may last 6 hours a day in the background; then [onTimeout] is called, and the rest is done
 *   the next time the app is opened.
 */
class ScribeService : Service() {
    private val app get() = application as ScribeApp
    private val scope = MainScope()
    private val wakeLock by lazy {
        getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "scribe:service").apply { setReferenceCounted(false) }
    }

    private var microphone: Microphone? = null
    private var recordingSince = 0L

    /** What the recording becomes. The recorder's thread reads it too. */
    @Volatile
    private var kind = Kind.DICTATION
    private var downloading: Job? = null
    private var writing: Job? = null

    /** A note came in while the last one was being finished. */
    private var writeMore = false
    private var lastStart = 0

    /** The types it is in the foreground with, or null when it is not. */
    private var types: Int? = null
    private var destroyed = false

    override fun onCreate() {
        super.onCreate()
        val channels = getSystemService(NotificationManager::class.java)
        for ((id, name) in listOf(RECORDING_CHANNEL to R.string.recording_channel, WORK_CHANNEL to R.string.work_channel)) {
            channels.createNotificationChannel(NotificationChannel(id, getString(name), NotificationManager.IMPORTANCE_LOW))
        }
        scope.launch {
            app.downloads.state.map { (it as? Downloads.State.Running)?.percent() }.distinctUntilChanged().collect {
                if (it != null && microphone == null) updateNotification()
            }
        }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        lastStart = startId
        when (intent?.action) {
            RECORD -> record(noteId = newEntryId())
            RECORD_CLIP -> record(noteId = null)
            STOP -> {
                // A stop that finds nothing to stop comes from a widget that was not up to date: Android ended the app
                // while it recorded. What was said until then is a note by now, and this tap allows writing it down.
                microphone?.stop() ?: write()
            }
            MAKE_NOTE -> become(Kind.NOTE)
            MAKE_TRANSCRIPTION -> become(Kind.DICTATION)
            DOWNLOAD -> SPEECH_MODELS.firstOrNull { it.id == intent.getStringExtra(MODEL) }?.let(::download)
            STOP_DOWNLOAD -> downloading?.cancel()
            // Null: Android ended the app and started the service again. What it was doing is put right by then.
            WRITE, null -> write()
        }
        // Android ends an app whose service was started for the foreground and doesn't go there within seconds,
        // also when it turns out that there is nothing to do.
        val shown = goForeground()
        if (!isBusy()) finish() else if (!shown && microphone == null) cancelWork()
        return if (isBusy()) START_STICKY else START_NOT_STICKY
    }

    private fun isBusy() = microphone != null || downloading != null || writing != null

    // Recording

    private fun record(noteId: String?) {
        if (microphone != null) return
        if (!mayRecord(this)) return recordingFailed(getString(R.string.no_microphone_permission))
        val microphone = Microphone()
        this.microphone = microphone
        kind = Kind.DICTATION
        recordingSince = SystemClock.elapsedRealtime()
        // The notification reads it.
        val running = Recording.Running(0, startedAt = recordingSince, noteId = noteId)
        app.recording.value = running
        // Before the microphone is opened: until then Android 11 and later would give it silence.
        if (!goForeground()) {
            this.microphone = null
            return recordingFailed(getString(R.string.recording_not_allowed))
        }
        RecordWidget.refresh(this)
        thread(name = "recorder", priority = Thread.MAX_PRIORITY) {
            val heard = record(microphone, running)
            mainExecutor.execute { recorded(heard) }
        }
    }

    /** The owner said while talking what this is to be. Saved at once, in case the phone ends the app. */
    private fun become(kind: Kind) {
        val id = (app.recording.value as? Recording.Running)?.noteId
        if (microphone == null || id == null) return
        this.kind = kind
        app.recording.update { if (it is Recording.Running) it.copy(isNote = kind == Kind.NOTE) else it }
        app.scope.launch(Dispatchers.IO) { app.notes.setKind(id, kind) }
    }

    /** On the recorder's thread, until somebody stops it. */
    private fun record(microphone: Microphone, running: Recording.Running): Heard {
        val id = running.noteId
        var heard = Heard(getString(R.string.recording_not_saved))
        try {
            heard = microphone.record({ if (id != null) app.notes.startRecording(id) else app.clips.newRecording() }) { samples, level, silenced ->
                app.recording.value = running.copy(
                    seconds = (samples / SAMPLE_RATE).toInt(), level = level, isNote = kind == Kind.NOTE, silenced = silenced,
                )
            }
            // Also when something went wrong: what was recorded until then is kept.
            if (id != null) {
                // Once more, for a press in the moment before the entry was there.
                app.notes.setKind(id, kind)
                app.notes.stopRecording(id, heard.problem, heard.silent)
            }
        } catch (e: SQLException) {
            Log.w(TAG, "The note could not be saved", e)
        } catch (e: IOException) {
            Log.w(TAG, "The note could not be saved", e)
        }
        return heard
    }

    private fun recorded(heard: Heard) {
        microphone = null
        app.recording.value = Recording.Stopped(heard.problem)
        if (!destroyed) {
            write()
            showOrFinish()
        }
        RecordWidget.refresh(this)
    }

    private fun recordingFailed(problem: String) {
        app.recording.value = Recording.Stopped(problem)
        RecordWidget.refresh(this)
    }

    // Downloading

    private fun download(model: SpeechModel) {
        if (downloading != null) return
        downloading = work({ app.downloads.download(model) }) {
            downloading = null
            // Notes may be waiting for just this model.
            write()
        }
    }

    // Writing notes down

    private fun write() {
        writeMore = true
        if (writing != null) return
        writing = work({
            app.mended.join()
            while (writeMore) {
                writeMore = false
                app.writer.writeAll()
            }
            withContext(Dispatchers.IO) { app.deleteOldSound() }
        }) {
            writing = null
        }
    }

    /** [after] always runs, also when [block] was cancelled before it began. */
    private fun work(block: suspend () -> Unit, after: () -> Unit): Job {
        val job = scope.launch { block() }
        job.invokeOnCompletion {
            mainExecutor.execute {
                if (!destroyed) {
                    after()
                    showOrFinish()
                    RecordWidget.refresh(this)
                }
            }
        }
        return job
    }

    /** Android 15 and later: the `dataSync` hours of the day are used up. */
    @RequiresApi(Build.VERSION_CODES.VANILLA_ICE_CREAM)
    override fun onTimeout(startId: Int, fgsType: Int) {
        Log.w(TAG, "Android's time for work in the background is used up")
        cancelWork()
        if (microphone != null) goForeground(ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE) else stopSelf()
    }

    // The foreground

    private fun neededTypes(): Int {
        val microphoneType = when {
            microphone == null -> 0
            // Android 10 has no type for the microphone and asks for none.
            Build.VERSION.SDK_INT < Build.VERSION_CODES.R -> 0
            else -> ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE
        }
        val working = writing != null || downloading != null || microphone == null
        return microphoneType or if (working) ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC else 0
    }

    /** Shows the notification with the types that fit what is going on. Returns whether Android allowed it. */
    private fun goForeground(types: Int = neededTypes()): Boolean = try {
        ServiceCompat.startForeground(this, NOTIFICATION, notification(), types)
        this.types = types
        wakeLock.acquire(LONGEST_WAKE_MILLIS)
        true
    } catch (e: RuntimeException) {
        // IllegalStateException when the app may not start this now, SecurityException without the permission.
        Log.w(TAG, "Android did not allow the service in the foreground", e)
        false
    }

    /**
     * After something ended. Android looks again at whether the app may use the microphone each time a service goes
     * to the foreground, and nobody has just tapped anything now: so while it records this keeps the types it has,
     * and only the notification changes.
     */
    private fun showOrFinish() {
        if (!isBusy()) return finish()
        val now = types
        val needed = neededTypes()
        if (now != null && (needed or now) == now && (microphone != null || needed == now)) {
            updateNotification()
        } else if (!goForeground(needed) && microphone == null) {
            // What waits goes on waiting until the app is opened.
            cancelWork()
        }
    }

    private fun finish() {
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        types = null
        if (wakeLock.isHeld) wakeLock.release()
        // With the number, so that something asked for in the meantime keeps the service.
        stopSelf(lastStart)
    }

    private fun cancelWork() {
        downloading?.cancel()
        writing?.cancel()
    }

    private fun updateNotification() {
        // Without the permission for it Android hides it, and the service runs all the same.
        getSystemService(NotificationManager::class.java).notify(NOTIFICATION, notification())
    }

    private fun notification(): Notification {
        val open = PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
        val download = app.downloads.state.value as? Downloads.State.Running
        val recording = microphone != null
        val isNote = kind == Kind.NOTE
        // A clip of the speed test is neither a note nor a transcription.
        val isEntry = (app.recording.value as? Recording.Running)?.noteId != null
        val builder = NotificationCompat.Builder(this, if (recording) RECORDING_CHANNEL else WORK_CHANNEL)
            .setSmallIcon(R.drawable.ic_mic)
            .setContentIntent(open)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setSilent(true)
        when {
            recording -> builder
                .setContentTitle(getString(if (isNote) R.string.recording_note_title else R.string.recording_title))
                .setContentText(getString(R.string.recording_text))
                .setCategory(NotificationCompat.CATEGORY_SERVICE)
                .setUsesChronometer(true)
                .setWhen(System.currentTimeMillis() - (SystemClock.elapsedRealtime() - recordingSince))
                // It says nothing private, and this way it can be stopped with the phone locked.
                .setVisibility(NotificationCompat.VISIBILITY_PUBLIC)
                .addAction(0, getString(R.string.recording_stop), stopIntent(this))
            download != null -> builder
                .setContentTitle(getString(R.string.downloading_title, download.model.name))
                .setProgress(100, download.percent(), false)
                .addAction(0, getString(R.string.stop), pending(this, STOP_DOWNLOAD))
            else -> builder.setContentTitle(getString(R.string.writing_title))
        }
        // For when the phone is locked or another app is in front.
        if (recording && isEntry) {
            if (isNote) {
                builder.addAction(0, getString(R.string.recording_no_note), pending(this, MAKE_TRANSCRIPTION))
            } else {
                builder.addAction(0, getString(R.string.recording_make_note), pending(this, MAKE_NOTE))
            }
        }
        // At once while recording. Writing is most often done before Android would show anything.
        if (recording) builder.setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE)
        return builder.build()
    }

    override fun onDestroy() {
        destroyed = true
        microphone?.stop()
        scope.cancel()
        if (wakeLock.isHeld) wakeLock.release()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    companion object {
        private const val TAG = "ScribeService"
        private const val NOTIFICATION = 1
        private const val RECORDING_CHANNEL = "recording"
        private const val WORK_CHANNEL = "work"
        private const val LONGEST_WAKE_MILLIS = 12 * 3_600_000L

        internal const val RECORD = "dev.n8builds.scribe.RECORD"
        internal const val MAKE_NOTE = "dev.n8builds.scribe.MAKE_NOTE"
        internal const val MAKE_TRANSCRIPTION = "dev.n8builds.scribe.MAKE_TRANSCRIPTION"
        internal const val RECORD_CLIP = "dev.n8builds.scribe.RECORD_CLIP"
        internal const val STOP = "dev.n8builds.scribe.STOP"
        internal const val DOWNLOAD = "dev.n8builds.scribe.DOWNLOAD"
        internal const val STOP_DOWNLOAD = "dev.n8builds.scribe.STOP_DOWNLOAD"
        internal const val WRITE = "dev.n8builds.scribe.WRITE"
        internal const val MODEL = "model"

        private fun Downloads.State.Running.percent() = (bytes * 100 / max(1L, model.bytes)).toInt()

        fun mayRecord(context: Context) =
            ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

        /** The rest is for while the app is on the screen: only then does Android allow these. */
        fun startRecording(context: Context) = start(context, RECORD)
        fun makeNote(context: Context, yes: Boolean) = start(context, if (yes) MAKE_NOTE else MAKE_TRANSCRIPTION)
        fun recordClip(context: Context) = start(context, RECORD_CLIP)
        fun stopRecording(context: Context) = start(context, STOP)
        fun download(context: Context, model: SpeechModel) = start(context, DOWNLOAD) { putExtra(MODEL, model.id) }
        fun stopDownload(context: Context) = start(context, STOP_DOWNLOAD)
        fun write(context: Context) = start(context, WRITE)

        private fun start(context: Context, action: String, more: Intent.() -> Unit = {}) {
            try {
                ContextCompat.startForegroundService(context, intent(context, action).apply(more))
            } catch (e: IllegalStateException) {
                // The app left the screen in this very moment. What waits is done the next time.
                Log.w(TAG, "Android did not allow $action", e)
            }
        }

        private fun intent(context: Context, action: String) = Intent(context, ScribeService::class.java).setAction(action)

        /**
         * For the widget and the notification. Starting and stopping are two different ones: a widget that still
         * shows a recording after the app was ended must not start another when somebody taps "Stop".
         */
        fun recordIntent(context: Context): PendingIntent = pending(context, RECORD)
        fun stopIntent(context: Context): PendingIntent = pending(context, STOP)

        private fun pending(context: Context, action: String): PendingIntent =
            PendingIntent.getForegroundService(context, 0, intent(context, action), PendingIntent.FLAG_IMMUTABLE)
    }
}
