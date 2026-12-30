package dev.n8builds.scribe.notes

import dev.n8builds.scribe.models.SpeechModel
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/** Something that turns sound into text with one model, away from the app's own process. */
interface Engine {
    /** [onProgress] gets how much is done, from 0 to 1. Throws [EngineFailure]. */
    suspend fun write(sound: File, onProgress: (Float) -> Unit): String

    suspend fun close()
}

/** [message] is in plain words. [ended]: the engine is gone, for example because the phone ran out of memory. */
class EngineFailure(override val message: String, val ended: Boolean) : Exception(message)

/** Gives every waiting note its text, one after the other, with a model that is loaded once for all of them. */
class NoteWriter(
    private val store: NoteStore,
    /** Held while a model is loaded. The speed test takes it too: two models at once are too much for a phone. */
    private val turn: Mutex,
    private val chosen: () -> SpeechModel,
    private val isInstalled: (SpeechModel) -> Boolean,
    private val open: (SpeechModel) -> Engine,
) {
    data class Progress(val noteId: String, val done: Float)

    private val mutableProgress = MutableStateFlow<Progress?>(null)
    val progress: StateFlow<Progress?> = mutableProgress.asStateFlow()

    /** Whether there is something to do and a model to do it with. */
    suspend fun canWrite(): Boolean = withContext(Dispatchers.IO) { isInstalled(chosen()) && store.waiting() > 0 }

    /**
     * Returns when no note waits any more, there is no model, or the engine was ended: then the rest would most
     * likely end it too, so they wait for the next time.
     */
    suspend fun writeAll() {
        if (!canWrite()) return
        turn.withLock {
            var engine: Engine? = null
            var loaded: SpeechModel? = null
            try {
                while (true) {
                    val model = chosen()
                    if (!withContext(Dispatchers.IO) { isInstalled(model) }) return
                    if (loaded != model) {
                        engine?.close()
                        engine = open(model)
                        loaded = model
                    }
                    // Not to be cancelled half way, or the note would be left as one that is being written.
                    val note = withContext(NonCancellable + Dispatchers.IO) { store.startWriting() } ?: return
                    if (!write(note, engine!!)) return
                }
            } finally {
                mutableProgress.value = null
                withContext(NonCancellable) { engine?.close() }
            }
        }
    }

    /** Returns whether the engine is still there. */
    private suspend fun write(note: Entry, engine: Engine): Boolean {
        val id = note.id
        mutableProgress.value = Progress(id, 0f)
        try {
            val sound = note.sound ?: throw EngineFailure("The sound of this note is gone.", ended = false)
            val text = engine.write(sound) { mutableProgress.value = Progress(id, it) }
            withContext(NonCancellable + Dispatchers.IO) { store.wrote(id, text) }
        } catch (e: EngineFailure) {
            withContext(NonCancellable + Dispatchers.IO) { store.notWritten(id, e.message) }
            return !e.ended
        } catch (e: CancellationException) {
            withContext(NonCancellable + Dispatchers.IO) { store.writeLater(id) }
            throw e
        }
        return true
    }
}
