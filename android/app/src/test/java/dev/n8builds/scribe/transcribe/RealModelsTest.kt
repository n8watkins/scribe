package dev.n8builds.scribe.transcribe

import dev.n8builds.scribe.audio.Samples
import dev.n8builds.scribe.audio.readWav
import dev.n8builds.scribe.models.ModelStore
import dev.n8builds.scribe.models.SPEECH_MODELS
import dev.n8builds.scribe.models.SpeechModel
import dev.n8builds.scribe.speedtest.ProcessStatus
import java.io.File
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.junit.runners.Parameterized

/**
 * Downloads each model with the app's own code and lets it write down the bundled clips, on the PC.
 * Off unless asked for: see `scribe.realModels` in app/build.gradle.kts. Its times say nothing about a phone.
 */
@RunWith(Parameterized::class)
class RealModelsTest(private val model: SpeechModel, @Suppress("unused") private val id: String) {

    private fun clip(name: String) = Samples(File("src/main/assets/clips/$name").inputStream().use(::readWav))

    @Test
    fun `writes down the bundled clips`() {
        val folder = System.getProperty("scribe.realModels")
        assumeTrue("scribe.realModels is not set", folder != null)
        val store = ModelStore(File(folder!!))
        store.download(model) {}

        val before = ProcessStatus.read().ownMb
        openTranscriber(model, store.folder(model)).use { transcriber ->
            println("== ${model.id}: ${ProcessStatus.read().ownMb - before} MB of its own after loading")
            val expected = mapOf(
                "kennedy-11s.wav" to listOf("fellow americans", "ask what you can do for your country"),
                // From the first piece, a middle one and the last.
                "gettysburg-60s.wav" to listOf("orders to bring on an engagement", "gettysburg area", "initiative"),
            )
            for ((name, words) in expected) {
                val samples = clip(name)
                val started = System.nanoTime()
                val text = transcriber.transcribe(samples)
                println("$name, ${(System.nanoTime() - started) / 1_000_000} ms, own memory ${ProcessStatus.read().ownMb - before} MB: $text")
                for (word in words) assertTrue("\"$word\" is missing in: $text", word in text.lowercase())
            }
        }
    }

    companion object {
        @JvmStatic
        @Parameterized.Parameters(name = "{1}")
        fun models() = SPEECH_MODELS.map { arrayOf(it, it.id) }
    }
}
