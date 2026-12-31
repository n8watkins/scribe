package dev.n8builds.scribe.speedtest

import android.app.Service
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.Message
import android.os.Messenger
import android.os.Process
import android.os.RemoteException
import android.util.Log
import dev.n8builds.scribe.ScribeApp
import dev.n8builds.scribe.audio.Samples
import dev.n8builds.scribe.models.SPEECH_MODELS
import dev.n8builds.scribe.transcribe.openTranscriber
import dev.n8builds.scribe.transcribe.transcribe
import kotlin.concurrent.thread

/**
 * Runs one model on one clip in a process of its own (`:engine` in the manifest) and ends that process with it.
 *
 * So each run starts with nothing loaded, the peak memory Linux keeps for the process is that of this run alone,
 * and when Android ends the process for using too much, the app is still there to say so.
 */
class EngineService : Service() {
    private var started = false

    private val inbox = Messenger(
        Handler(Looper.getMainLooper()) { message ->
            if (message.what == RUN && !started) {
                started = true
                val request = message.data
                val reply = message.replyTo
                reply.tell(STARTED, Bundle().apply { putInt(PID, Process.myPid()) })
                thread(name = "engine") { run(request, reply) }
            }
            true
        },
    )

    private fun run(request: Bundle, reply: Messenger) {
        try {
            reply.tell(DONE, measure(request.getString(MODEL).orEmpty(), request.getString(CLIP).orEmpty(), reply).toBundle())
        } catch (e: Exception) {
            Log.w(TAG, "The run failed", e)
            reply.tell(FAILED, Bundle().apply { putString(REASON, e.message ?: e.javaClass.simpleName) })
        }
    }

    private fun measure(modelId: String, clipId: String, reply: Messenger): Measurement {
        val app = application as ScribeApp
        val model = SPEECH_MODELS.single { it.id == modelId }
        val samples = Samples(app.clips.samples(clipId))
        val memory = OwnMemoryWatch()
        try {
            reply.tell(LOADING)
            val loadStarted = System.nanoTime()
            openTranscriber(model, app.models.folder(model)).use { transcriber ->
                val firstStarted = System.nanoTime()
                reply.tell(FIRST)
                val text = transcriber.transcribe(samples)
                val firstEnded = System.nanoTime()
                reply.tell(SECOND)
                val secondStarted = System.nanoTime()
                transcriber.transcribe(samples)
                val secondEnded = System.nanoTime()
                val status = ProcessStatus.read()
                return Measurement(
                    loadSeconds = (firstStarted - loadStarted) / 1e9,
                    firstSeconds = (firstEnded - firstStarted) / 1e9,
                    secondSeconds = (secondEnded - secondStarted) / 1e9,
                    peakMb = status.peakMb,
                    peakOwnMb = maxOf(memory.stop(), status.ownMb),
                    cores = status.cores,
                    text = text,
                )
            }
        } finally {
            memory.stop()
        }
    }

    override fun onBind(intent: Intent?): IBinder = inbox.binder

    /** The app has its answer, or gave up. Ending the process also stops a run that is still going. */
    override fun onDestroy() {
        super.onDestroy()
        Process.killProcess(Process.myPid())
    }

    private fun Messenger.tell(what: Int, data: Bundle = Bundle.EMPTY) {
        try {
            send(Message.obtain(null, what).apply { this.data = data })
        } catch (e: RemoteException) {
            Log.w(TAG, "The app is gone", e)
        }
    }

    companion object {
        private const val TAG = "EngineService"

        const val RUN = 1
        const val STARTED = 2
        const val LOADING = 3
        const val FIRST = 4
        const val SECOND = 5
        const val DONE = 6
        const val FAILED = 7

        const val MODEL = "model"
        const val CLIP = "clip"
        const val PID = "pid"
        const val REASON = "reason"
    }
}

/** Linux keeps the peak of all memory but not of the process's own part, so that one is looked at 20 times a second. */
private class OwnMemoryWatch {
    @Volatile
    private var running = true
    private var peakMb = 0
    private val watcher = thread(name = "memory-watch") {
        while (running) {
            peakMb = maxOf(peakMb, ProcessStatus.read().ownMb)
            Thread.sleep(50)
        }
    }

    fun stop(): Int {
        running = false
        watcher.join()
        return peakMb
    }
}
