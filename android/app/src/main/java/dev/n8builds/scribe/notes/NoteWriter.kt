package dev.n8builds.scribe.notes

import dev.n8builds.scribe.models.SpeechModel
import dev.n8builds.scribe.transcribe.joinParts
import java.io.File
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/**
 * The next part of a text, and the sample of the sound it goes up to. [done] is how much of all the sound that is, from
 * 0 to 1. [text] is null while the model keeps it to itself.
 */
data class Part(val text: String?, val to: Int, val done: Float)

/** Something that turns sound into text with one model, away from the app's own process. */
interface Engine {
    /** Writes down [sound] without its first [from] samples, part by part. Fails with [EngineFailure]. */
    fun write(sound: File, from: Int): Flow<Part>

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
            val sound = note.sound ?: throw EngineFailure("The sound of this recording is gone.", ended = false)
            // Saved part by part: an hour of speech takes long, and what stops it must not cost what is written.
            val before = withContext(Dispatchers.IO) { store.written(id) }
            var text = before.text
            engine.write(sound, before.to).collect { part ->
                if (part.text != null) {
                    text = joinParts(listOf(text, part.text))
                    withContext(NonCancellable + Dispatchers.IO) { store.wrotePart(id, NoteStore.Written(text, part.to)) }
                }
                mutableProgress.value = Progress(id, part.done)
            }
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
