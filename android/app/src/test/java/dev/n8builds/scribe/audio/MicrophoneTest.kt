package dev.n8builds.scribe.audio

import android.media.AudioRecord
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.shadows.ShadowAudioRecord

/** What happens to a long recording when something comes between. */
@RunWith(RobolectricTestRunner::class)
class MicrophoneTest {
    @get:Rule
    val folder = TemporaryFolder()

    /** What the microphone answers, by how often it was asked. */
    private var hear: (Int) -> Int = { 1000 }
    private var asked = 0
    private val microphones = mutableSetOf<AudioRecord>()

    @Before
    fun start() {
        ShadowAudioRecord.setSourceProvider {
            object : ShadowAudioRecord.AudioRecordSource {
                override fun readInShortArray(audioData: ShortArray, offset: Int, size: Int, isBlocking: Boolean): Int {
                    if (!isBlocking) return 0
                    val heard = hear(asked++)
                    if (heard < 0) return heard
                    audioData.fill(heard.toShort(), offset, offset + size)
                    return size
                }
            }
        }
    }

    private class Result(val heard: Heard, val sound: FloatArray, val silenced: Set<Boolean>)

    private fun record(seconds: Int, isSilenced: (AudioRecord) -> Boolean = { false }): Result {
        val file = File(folder.root, "x.wav")
        val microphone = Microphone(retryMillis = 0) {
            microphones += it
            isSilenced(it)
        }
        val seen = mutableSetOf<Boolean>()
        val heard = microphone.record({ file }) { samples, _, silenced ->
            seen += silenced
            if (samples >= seconds * SAMPLE_RATE) microphone.stop()
        }
        return Result(heard, file.inputStream().use(::readWav), seen)
    }

    @Test
    fun `a phone call leaves a silent part, and what was said before and after it is there`() {
        // From second 20 to second 80 of 100.
        hear = { if (it in 200 until 800) 0 else 1000 }
        val result = record(100) { asked in 200 until 800 }
        assertEquals("About 60 seconds of this is silent, because a call or another app had the microphone.", result.heard.problem)
        assertEquals(false, result.heard.silent)
        assertEquals(100 * SAMPLE_RATE, result.sound.size)
        assertTrue(result.sound[19 * SAMPLE_RATE] > 0)
        assertEquals(0f, result.sound[50 * SAMPLE_RATE])
        assertTrue(result.sound[81 * SAMPLE_RATE] > 0)
        assertEquals(setOf(false, true), result.silenced)
    }

    @Test
    fun `an ordinary recording has nothing to say about itself`() {
        val result = record(5)
        assertNull(result.heard.problem)
        assertEquals(1, microphones.size)
    }

    @Test
    fun `a microphone that dies is opened again and the recording goes on`() {
        hear = { if (it == 30 || it == 31) AudioRecord.ERROR_DEAD_OBJECT else 1000 }
        val result = record(10)
        assertEquals("The microphone stopped for a moment, so a few words may be missing.", result.heard.problem)
        assertEquals(10 * SAMPLE_RATE, result.sound.size)
        assertEquals("Two of them died", 100 + 2, asked)
        assertEquals("The one in between said nothing at all", 2, microphones.size)
    }

    @Test
    fun `a microphone that stays dead ends the recording and keeps it`() {
        hear = { if (it >= 30) AudioRecord.ERROR_DEAD_OBJECT else 1000 }
        val result = record(10)
        assertTrue("until then" in result.heard.problem!!)
        assertEquals(3 * SAMPLE_RATE, result.sound.size)
        assertEquals(30 + 1 + Microphone.MOST_FAILURES, asked)
    }

    @Test
    fun `a phone that does not say whether it is silenced still records`() {
        val file = File(folder.root, "y.wav")
        val microphone = Microphone()
        assertNull(microphone.record({ file }) { samples, _, _ -> if (samples >= 2 * SAMPLE_RATE) microphone.stop() }.problem)
    }
}
