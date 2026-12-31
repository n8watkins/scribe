package dev.n8builds.scribe

import android.content.Context
import dev.n8builds.scribe.models.DEFAULT_MODEL
import dev.n8builds.scribe.models.SPEECH_MODELS
import dev.n8builds.scribe.transcribe.exitReason
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment

@RunWith(RobolectricTestRunner::class)
class SettingsTest {
    private val saved = RuntimeEnvironment.getApplication().getSharedPreferences("test", Context.MODE_PRIVATE)

    @Test
    fun `text is kept for good and sound for 30 days until something else is chosen`() {
        val settings = Settings(saved)
        assertEquals(DEFAULT_MODEL, settings.model.value.id)
        assertEquals(30, settings.soundDays.value)
        settings.setModel(SPEECH_MODELS.last())
        settings.setSoundDays(null)
        val later = Settings(saved)
        assertEquals(SPEECH_MODELS.last(), later.model.value)
        assertNull(later.soundDays.value)
    }

    @Test
    fun `a model that is no longer offered becomes the default`() {
        saved.edit().putString("model", "gone").commit()
        assertEquals(DEFAULT_MODEL, Settings(saved).model.value.id)
    }

    @Test
    fun `Android 17 ending the engine for its memory is said in plain words`() {
        for (reason in listOf(exitReason(17), exitReason(13, "MemoryLimiter:AnonSwap"))) assertTrue(reason, "used more memory" in reason)
        assertTrue("13" in exitReason(13, "something else"))
    }
}
