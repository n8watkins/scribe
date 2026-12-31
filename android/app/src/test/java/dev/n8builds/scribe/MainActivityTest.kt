package dev.n8builds.scribe

import android.Manifest
import android.content.ClipboardManager
import android.content.Intent
import androidx.compose.ui.test.hasSetTextAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.v2.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performTextInput
import androidx.compose.ui.test.performTextReplacement
import dev.n8builds.scribe.audio.SAMPLE_RATE
import dev.n8builds.scribe.audio.WavWriter
import dev.n8builds.scribe.notes.Kind
import dev.n8builds.scribe.notes.newEntryId
import dev.n8builds.scribe.sync.Outgoing
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

/** The whole app, with real notes in its real database, as somebody uses it. */
@RunWith(RobolectricTestRunner::class)
@Config(application = ScribeApp::class, qualifiers = "w411dp-h914dp-420dpi")
class MainActivityTest {
    private val app = RuntimeEnvironment.getApplication() as ScribeApp
    private val roof = note("Ask Sam about the roof")
    private val rice = note("Buy rice and limes")

    @get:Rule
    val compose = createAndroidComposeRule<MainActivity>()

    /** What the app does at its start must be over before the next test, or its failure would count there. */
    @After
    fun close() {
        runBlocking { app.mended.join() }
        compose.activityRule.scenario.close()
    }

    private fun note(text: String): String {
        val id = newEntryId()
        WavWriter(app.notes.startRecording(id)).use { it.write(ShortArray(SAMPLE_RATE) { 900 }, SAMPLE_RATE) }
        app.notes.stopRecording(id, null)
        app.notes.startWriting()
        app.notes.wrote(id, text)
        return id
    }

    private fun waitFor(text: String) = compose.waitUntil(10_000) { compose.onAllNodesWithText(text).fetchSemanticsNodes().isNotEmpty() }
    private fun waitForNo(text: String) = compose.waitUntil(10_000) { compose.onAllNodesWithText(text).fetchSemanticsNodes().isEmpty() }

    @Test
    fun `search, open, edit and copy a note`() {
        waitFor("Ask Sam about the roof")
        compose.onNode(hasSetTextAction()).performTextInput("SAM")
        waitForNo("Buy rice and limes")
        compose.onNodeWithText("Ask Sam about the roof").performClick()

        waitFor("Edit")
        compose.onNodeWithText("Edit").performClick()
        compose.onNode(hasSetTextAction()).performTextReplacement("Ask Sam about the gutter")
        compose.onNodeWithText("Save").performClick()
        waitFor("Copy")
        waitFor("Ask Sam about the gutter")
        compose.onNodeWithText("Copy").performClick()
        val copied = app.getSystemService(ClipboardManager::class.java).primaryClip!!.getItemAt(0).text
        assertEquals("Ask Sam about the gutter", copied)

        compose.onNodeWithText("Share").performClick()
        val shared = shadowOf(compose.activity).nextStartedActivity.getParcelableExtra(Intent.EXTRA_INTENT, Intent::class.java)!!
        assertEquals("Ask Sam about the gutter", shared.getStringExtra(Intent.EXTRA_TEXT))
        assertEquals("Ask Sam about the gutter", app.notes.get(roof)!!.text)
    }

    private fun deleteRice() {
        waitFor("Buy rice and limes")
        compose.onNodeWithText("Buy rice and limes").performClick()
        waitFor("Delete")
        compose.onNodeWithText("Delete").performClick()
        compose.onAllNodes(hasText("Delete"))[1].performClick()
        waitFor("Undo")
        waitForNo("Buy rice and limes")
    }

    @Test
    fun `a deleted note comes back with undo`() {
        deleteRice()
        compose.onNodeWithText("Undo").performClick()
        waitFor("Buy rice and limes")
        assertEquals("Buy rice and limes", app.notes.get(rice)!!.text)
    }

    @Test
    fun `a deleted note is gone after a while`() {
        deleteRice()
        compose.mainClock.advanceTimeBy(20_000)
        waitForNo("Undo")
        compose.waitUntil(10_000) { app.notes.toSend(50).entries.any { it.id == rice && it is Outgoing.Removal } }
        app.notes.undelete(rice)
        assertNull(app.notes.get(rice))
    }

    @Test
    fun `settings, the speed test and back`() {
        waitFor("Buy rice and limes")
        compose.onNodeWithContentDescription("Settings").performClick()
        waitFor("Speed test")
        compose.runOnUiThread { compose.activity.onBackPressedDispatcher.onBackPressed() }
        waitFor("Buy rice and limes")
        assertEquals(2, app.notes.list(null).size)
    }

    @Test
    fun `a transcription becomes a note, and one list shows both`() {
        waitFor("Buy rice and limes")
        compose.onNodeWithText("Buy rice and limes").performClick()
        waitFor("Make it a note")
        compose.onNodeWithText("Make it a note").performClick()
        waitFor("Make it a transcription")
        assertEquals(Kind.NOTE, app.notes.get(rice)!!.kind)
        compose.runOnUiThread { compose.activity.onBackPressedDispatcher.onBackPressed() }
        waitFor("Buy rice and limes")
        waitFor("Ask Sam about the roof")
        assertEquals(1, compose.onAllNodes(hasText("Note, ", substring = true)).fetchSemanticsNodes().size)
    }

    @Test
    fun `the record button starts the service`() {
        shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO, Manifest.permission.POST_NOTIFICATIONS)
        waitFor("Buy rice and limes")
        compose.onNodeWithContentDescription("Record").performClick()
        compose.waitForIdle()
        assertEquals(ScribeService.RECORD, shadowOf(app).nextStartedService?.action)
    }
}
