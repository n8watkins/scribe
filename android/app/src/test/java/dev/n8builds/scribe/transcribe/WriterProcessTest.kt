package dev.n8builds.scribe.transcribe

import android.app.Application
import android.content.ComponentName
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.Message
import android.os.Messenger
import dev.n8builds.scribe.models.SPEECH_MODELS
import dev.n8builds.scribe.notes.EngineFailure
import dev.n8builds.scribe.notes.Part
import java.io.File
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.toList
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf

/** The app's side of the engine's process, with messages like those of [WriterService]. */
@RunWith(RobolectricTestRunner::class)
class WriterProcessTest {
    private val app: Application = RuntimeEnvironment.getApplication()
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private var request: Bundle? = null

    /** What the service answers. */
    private var answer: (Messenger) -> Unit = {}

    private val service = Messenger(
        Handler(Looper.getMainLooper()) { message ->
            request = message.data
            answer(message.replyTo)
            true
        },
    )

    @After
    fun stop() = scope.cancel()

    private fun Messenger.tell(what: Int, vararg values: Pair<String, Any?>) = send(
        Message.obtain(null, what).apply {
            data = Bundle().apply {
                for ((name, value) in values) when (value) {
                    is Int -> putInt(name, value)
                    is Float -> putFloat(name, value)
                    else -> putString(name, value as String?)
                }
            }
        },
    )

    private fun Messenger.part(text: String?, to: Int, done: Float) =
        tell(WriterService.PART, WriterService.TEXT to text, WriterService.SAMPLES to to, WriterService.FRACTION to done)

    private fun <T> Deferred<T>.finish(): Result<T> {
        val end = System.nanoTime() + 20_000_000_000
        while (!isCompleted) {
            check(System.nanoTime() < end) { "Never finished" }
            shadowOf(Looper.getMainLooper()).idle()
            Thread.sleep(5)
        }
        @Suppress("OPT_IN_USAGE")
        return runCatching { getCompleted() }
    }

    private fun write(from: Int = 0): Result<List<Part>> {
        shadowOf(app).setComponentNameAndServiceForBindService(ComponentName(app, WriterService::class.java), service.binder)
        val engine = WriterProcess(app, SPEECH_MODELS[0])
        return scope.async { engine.write(File("x.wav"), from).toList() }.finish()
    }

    @Test
    fun `the parts come in order, and it is asked to go on from where it was`() {
        answer = {
            it.tell(WriterService.STARTED, WriterService.PID to 7)
            it.part(null, 400, 0.25f)
            it.part("One.", 800, 0.5f)
            it.part("", 1200, 0.75f)
            it.part("Two.", 1600, 1f)
            it.tell(WriterService.DONE)
        }
        assertEquals(
            listOf(Part(null, 400, 0.25f), Part("One.", 800, 0.5f), Part("", 1200, 0.75f), Part("Two.", 1600, 1f)),
            write(from = 300).getOrThrow(),
        )
        assertEquals(300, request!!.getInt(WriterService.SAMPLES))
        assertEquals("x.wav", request!!.getString(WriterService.SOUND))
        assertEquals(SPEECH_MODELS[0].id, request!!.getString(WriterService.MODEL))
    }

    @Test
    fun `a failure says why, and the engine is still there`() {
        answer = {
            it.part("One.", 800, 0.5f)
            it.tell(WriterService.FAILED, WriterService.TEXT to "Broken sound")
        }
        val failure = write().exceptionOrNull() as EngineFailure
        assertEquals("Broken sound", failure.message)
        assertFalse(failure.ended)
    }

    @Test
    fun `a process that ends is no engine any more`() {
        answer = {
            it.part("One.", 800, 0.5f)
            val connection = shadowOf(app).boundServiceConnections.single()
            Handler(Looper.getMainLooper()).post { connection.onServiceDisconnected(ComponentName(app, WriterService::class.java)) }
        }
        val failure = write().exceptionOrNull() as EngineFailure
        assertTrue(failure.ended)
        assertTrue("ended" in failure.message)
    }
}
