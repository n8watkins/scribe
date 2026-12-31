package dev.n8builds.scribe.speedtest

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.onRoot
import androidx.compose.ui.test.performClick
import com.github.takahirom.roborazzi.captureRoboImage
import dev.n8builds.scribe.audio.Clip
import dev.n8builds.scribe.audio.Recording
import dev.n8builds.scribe.models.SPEECH_MODELS
import dev.n8builds.scribe.models.SpeechModel
import dev.n8builds.scribe.ui.ScribeTheme
import org.junit.Assert.assertEquals
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.annotation.Config

/** The screen as the phone would show it, at the size of a Galaxy S20 FE. Pictures go to app/build/screenshots. */
@RunWith(RobolectricTestRunner::class)
@Config(qualifiers = "w412dp-h2400dp-420dpi")
class SpeedTestScreenTest {
    @get:Rule
    val compose = createComposeRule()

    private val clips = listOf(
        ClipRow(Clip("clips/a.wav", "Speech, 11 seconds", 11.0, bundled = true), chosen = true),
        ClipRow(Clip("clips/b.wav", "Audiobook, 60 seconds", 59.85, bundled = true), chosen = true),
        ClipRow(Clip("recording-1.wav", "My recording 1", 14.2, bundled = false), chosen = false),
    )

    private fun models(vararg installed: Int) =
        SPEECH_MODELS.mapIndexed { index, model -> ModelRow(model, index in installed, index in installed) }

    private val pressed = mutableListOf<String>()

    private fun show(state: SpeedTestState, picture: String) {
        var dark by mutableStateOf(true)
        compose.setContent { ScribeTheme(dark) { SpeedTestScreen(state, Presses(pressed)) {} } }
        compose.onRoot().captureRoboImage("build/screenshots/speed-test-$picture-dark.png")
        dark = false
        compose.onRoot().captureRoboImage("build/screenshots/speed-test-$picture-light.png")
    }

    @Test
    fun `at first there is nothing to run`() {
        show(SpeedTestState(models(), clips.take(2)), "1-first")
        compose.onNodeWithText("Run").assertIsNotEnabled()
        compose.onNodeWithText("Download a model first.").assertExists()
    }

    @Test
    fun `with a model and results`() {
        val state = SpeedTestState(
            models(0),
            clips,
            results = listOf(
                result(done("And so, my fellow Americans, ask not what your country can do for you.")),
                result(Outcome.Failed("Android ended it because the phone ran out of memory")),
            ),
        )
        show(state, "2-results")
        compose.onNodeWithText("Run").assertIsEnabled().performClick()
        compose.onNodeWithText("Copy results").performClick()
        assertEquals(listOf("run", "copy"), pressed)
    }

    @Test
    fun `nothing else starts during a download`() {
        show(SpeedTestState(models(2), clips, busy = Busy.Downloading(SPEECH_MODELS[0].id, 300_000_000)), "3-download")
        compose.onNodeWithText("Run").assertIsNotEnabled()
        compose.onNodeWithText("Record a clip").assertIsNotEnabled()
        compose.onNodeWithText("Stop").performClick()
        assertEquals(listOf("stop"), pressed)
    }

    @Test
    fun `during a run`() {
        val busy = Busy.Running(2, 4, "Parakeet v3", "Audiobook, 60 seconds", Stage.FIRST)
        show(SpeedTestState(models(0, 2), clips, busy = busy), "4-run")
        compose.onNodeWithText("Run 2 of 4: Parakeet v3, Audiobook, 60 seconds").assertExists()
        compose.onNodeWithText("Record a clip").assertIsNotEnabled()
    }

    @Test
    fun `during a recording`() {
        show(SpeedTestState(models(0), clips, recording = Recording.Running(7)), "5-recording")
        compose.onNodeWithText("Run").assertIsNotEnabled()
        compose.onNodeWithText("Stop recording (7 s)").performClick()
        assertEquals(listOf("stop recording"), pressed)
    }
}

private class Presses(private val pressed: MutableList<String>) : SpeedTestActions {
    override fun choose(model: SpeechModel, chosen: Boolean) = Unit
    override fun choose(clip: Clip, chosen: Boolean) = Unit
    override fun download(model: SpeechModel) = Unit
    override fun delete(model: SpeechModel) = Unit
    override fun delete(clip: Clip) = Unit
    override fun record() = Unit
    override fun stopRecording() { pressed += "stop recording" }
    override fun run() { pressed += "run" }
    override fun stop() { pressed += "stop" }
    override fun copyResults() { pressed += "copy" }
    override fun clearResults() = Unit
}
