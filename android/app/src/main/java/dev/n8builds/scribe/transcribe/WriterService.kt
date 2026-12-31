package dev.n8builds.scribe.transcribe

import android.app.Service
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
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
import dev.n8builds.scribe.audio.WavSound
import dev.n8builds.scribe.models.SPEECH_MODELS
import dev.n8builds.scribe.models.SpeechModel
import dev.n8builds.scribe.notes.Engine
import dev.n8builds.scribe.notes.EngineFailure
import dev.n8builds.scribe.notes.Part
import java.io.File
import java.util.concurrent.Executors
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.withTimeoutOrNull

/**
 * Writes notes down in a process of its own (`:writer` in the manifest), which ends when nothing is bound to it.
 *
 * A model needs up to a gigabyte. This way the phone has all of it back a moment after the last note, and when
 * Android ends the process for using too much, the app, its recording and its notes are not touched.
 */
class WriterService : Service() {
    private val worker = Executors.newSingleThreadExecutor()
    private var transcriber: Transcriber? = null

    private val inbox = Messenger(
        Handler(Looper.getMainLooper()) { message ->
            if (message.what == WRITE) {
                val request = message.data
                val reply = message.replyTo
                worker.execute { write(request, reply) }
            }
            true
        },
    )

    private fun write(request: Bundle, reply: Messenger) {
        reply.tell(STARTED, Bundle().apply { putInt(PID, Process.myPid()) })
        try {
            val open = transcriber ?: open(request.getString(MODEL).orEmpty()).also { transcriber = it }
            WavSound(File(request.getString(SOUND).orEmpty())).use { sound ->
                // Part by part: the text of a very long note does not fit in one message between processes.
                open.transcribe(sound, request.getInt(SAMPLES)) { text, to ->
                    reply.tell(PART, Bundle().apply {
                        putString(TEXT, text)
                        putInt(SAMPLES, to)
                        putFloat(FRACTION, to.toFloat() / sound.size)
                    })
                }
            }
            reply.tell(DONE)
        } catch (e: Exception) {
            Log.w(TAG, "The note could not be written", e)
            reply.tell(FAILED, Bundle().apply { putString(TEXT, e.message ?: e.javaClass.simpleName) })
        }
    }

    private fun open(modelId: String): Transcriber {
        val model = SPEECH_MODELS.single { it.id == modelId }
        return openTranscriber(model, (application as ScribeApp).models.folder(model))
    }

    override fun onBind(intent: Intent?): IBinder = inbox.binder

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
        private const val TAG = "WriterService"

        const val WRITE = 1
        const val STARTED = 2
        const val PART = 3
        const val DONE = 4
        const val FAILED = 5

        const val MODEL = "model"
        const val SOUND = "sound"
        const val PID = "pid"
        const val TEXT = "text"
        const val SAMPLES = "samples"
        const val FRACTION = "fraction"
    }
}

/** The app's side of [WriterService]: one process with one model, from the first note until [close]. */
class WriterProcess(private val context: Context, private val model: SpeechModel) : Engine {
    /** The process ended before its answer did. */
    private class Ended : Exception()

    /** What comes back for the note that is being written. */
    private var parts: Channel<Part>? = null
    private var pid = 0
    private var bound = false
    private val binder = CompletableDeferred<IBinder?>()
    private val ended = CompletableDeferred<Unit>()

    private val replies = Messenger(
        Handler(Looper.getMainLooper()) { message ->
            when (message.what) {
                WriterService.STARTED -> pid = message.data.getInt(WriterService.PID)
                WriterService.PART -> message.data.run {
                    parts?.trySend(Part(getString(WriterService.TEXT), getInt(WriterService.SAMPLES), getFloat(WriterService.FRACTION)))
                }
                WriterService.DONE -> parts?.close()
                WriterService.FAILED -> parts?.close(
                    EngineFailure(message.data.getString(WriterService.TEXT).orEmpty(), ended = false),
                )
            }
            true
        },
    )

    private val connection = object : ServiceConnection {
        override fun onServiceConnected(name: ComponentName, service: IBinder) {
            try {
                service.linkToDeath({ ended.complete(Unit) }, 0)
                binder.complete(service)
            } catch (_: RemoteException) {
                binder.complete(null)
            }
        }

        override fun onServiceDisconnected(name: ComponentName) {
            parts?.close(Ended())
        }

        override fun onNullBinding(name: ComponentName) {
            binder.complete(null)
        }
    }

    override fun write(sound: File, from: Int): Flow<Part> = flow {
        if (!bound) {
            bound = context.bindService(
                Intent(context, WriterService::class.java),
                connection,
                // As important as the app itself, so that the phone gives it the cores and does not end it first.
                Context.BIND_AUTO_CREATE or Context.BIND_IMPORTANT,
            )
            if (!bound) throw EngineFailure("The speech engine could not be started.", ended = true)
        }
        val service = withTimeoutOrNull(STARTING_MILLIS) { binder.await() }
            ?: throw EngineFailure("The speech engine could not be started.", ended = true)
        val mine = Channel<Part>(Channel.UNLIMITED)
        parts = mine
        try {
            Messenger(service).send(
                Message.obtain(null, WriterService.WRITE).apply {
                    replyTo = replies
                    data = Bundle().apply {
                        putString(WriterService.MODEL, model.id)
                        putString(WriterService.SOUND, sound.path)
                        putInt(WriterService.SAMPLES, from)
                    }
                },
            )
            emitAll(mine)
        } catch (_: RemoteException) {
            throw EngineFailure(whyEnded(context, pid) + ".", ended = true)
        } catch (_: Ended) {
            throw EngineFailure(whyEnded(context, pid) + ".", ended = true)
        } finally {
            parts = null
        }
    }

    /** Ends the process, also in the middle of a note, and waits until its memory is free again. */
    override suspend fun close() {
        if (!bound) return
        bound = false
        context.unbindService(connection)
        if (binder.isCompleted) withTimeoutOrNull(ENDING_MILLIS) { ended.await() }
    }

    private companion object {
        const val STARTING_MILLIS = 30_000L
        const val ENDING_MILLIS = 5_000L
    }
}
