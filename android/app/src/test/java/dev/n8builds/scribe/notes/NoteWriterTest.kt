package dev.n8builds.scribe.notes

import dev.n8builds.scribe.audio.WavWriter
import dev.n8builds.scribe.models.SPEECH_MODELS
import dev.n8builds.scribe.models.SpeechModel
import java.io.File
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.yield
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment

@RunWith(RobolectricTestRunner::class)
class NoteWriterTest {
    private val app = RuntimeEnvironment.getApplication()
    private var clock = 1_800_000_000_000L
    private val store = NoteStore(app, File(app.filesDir, "notes"), null) { clock++ }
    private val turn = Mutex()
    private var model = SPEECH_MODELS[0]
    private val installed = mutableSetOf(SPEECH_MODELS[0])
    private val log = mutableListOf<String>()
    private var answer: suspend (File) -> String = { "Text" }

    private val writer = NoteWriter(store, turn, { model }, { it in installed }) { FakeEngine(it) }

    private inner class FakeEngine(private val model: SpeechModel) : Engine {
        init {
            log += "open ${model.id}"
        }

        override suspend fun write(sound: File, onProgress: (Float) -> Unit): String {
            assertTrue(sound.exists())
            onProgress(0.5f)
            return answer(sound)
        }

        override suspend fun close() {
            log += "close ${model.id}"
        }
    }

    @After
    fun close() = store.close()

    private fun record(): String {
        val id = newEntryId()
        WavWriter(store.startRecording(id)).use { it.write(ShortArray(1600) { 500 }, 1600) }
        store.stopRecording(id, null)
        return id
    }

    private fun state(id: String) = store.get(id)!!.state

    @Test
    fun `one model is loaded once for all waiting notes`() = runBlocking {
        val ids = listOf(record(), record(), record())
        writer.writeAll()
        assertEquals(List(3) { "Text" }, ids.map { store.get(it)!!.text })
        assertEquals(listOf("open ${model.id}", "close ${model.id}"), log)
        assertNull(writer.progress.value)
        assertFalse(turn.isLocked)
    }

    @Test
    fun `without a model the notes wait and nothing is loaded`() = runBlocking {
        val id = record()
        installed.clear()
        assertFalse(writer.canWrite())
        writer.writeAll()
        assertEquals(NoteState.WAITING, state(id))
        assertEquals(emptyList<String>(), log)
    }

    @Test
    fun `a note recorded meanwhile is written too`() = runBlocking {
        record()
        var second: String? = null
        answer = {
            if (second == null) second = record()
            "Text"
        }
        writer.writeAll()
        assertEquals(NoteState.DONE, state(second!!))
    }

    @Test
    fun `one bad note does not hold up the others`() = runBlocking {
        val good = record()
        val bad = record()
        answer = { if (bad in it.name) throw EngineFailure("Broken sound", ended = false) else "Text" }
        writer.writeAll()
        assertEquals(NoteState.FAILED, state(bad))
        assertEquals("Broken sound", store.get(bad)!!.failure)
        assertEquals(NoteState.DONE, state(good))
    }

    @Test
    fun `an engine that was ended is not started again for the next note`() = runBlocking {
        val waits = record()
        val failed = record()
        answer = { throw EngineFailure("The phone ran out of memory.", ended = true) }
        writer.writeAll()
        assertEquals(NoteState.FAILED, state(failed))
        assertEquals(NoteState.WAITING, state(waits))
        assertEquals(1, log.count { it.startsWith("open") })
    }

    @Test
    fun `stopped half way, the note waits again`() = runBlocking {
        val id = record()
        val begun = CompletableDeferred<Unit>()
        answer = {
            begun.complete(Unit)
            awaitCancellation()
        }
        val job = launch { writer.writeAll() }
        begun.await()
        assertEquals(NoteWriter.Progress(id, 0.5f), writer.progress.value)
        assertEquals(NoteState.WRITING, state(id))
        job.cancelAndJoin()
        assertEquals(NoteState.WAITING, state(id))
        assertEquals("close ${model.id}", log.last())
        assertFalse(turn.isLocked)
    }

    @Test
    fun `it waits for the speed test`() = runBlocking {
        val id = record()
        turn.lock()
        val job = async { writer.writeAll() }
        repeat(20) { yield() }
        assertEquals(NoteState.WAITING, state(id))
        turn.unlock()
        job.await()
        assertEquals(NoteState.DONE, state(id))
    }

    @Test
    fun `another model picked meanwhile writes the next note`() = runBlocking {
        record()
        record()
        installed += SPEECH_MODELS[2]
        answer = {
            model = SPEECH_MODELS[2]
            "Text"
        }
        writer.writeAll()
        assertEquals(
            listOf(SPEECH_MODELS[0], SPEECH_MODELS[2]).flatMap { listOf("open ${it.id}", "close ${it.id}") },
            log,
        )
    }
}
