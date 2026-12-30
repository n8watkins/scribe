package dev.n8builds.scribe.transcribe

import dev.n8builds.scribe.audio.SAMPLE_RATE
import dev.n8builds.scribe.audio.readWav
import java.io.File
import kotlin.math.abs
import kotlin.math.sin
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class PiecesTest {
    private fun tone(seconds: Double) = FloatArray((seconds * SAMPLE_RATE).toInt()) { 0.5f * sin(it * 0.1f) }

    /** Speech-like sound: a tone with silence from each of [pauses] on, half a second long. */
    private fun toneWithPauses(seconds: Double, vararg pauses: Double) = tone(seconds).also { sound ->
        for (pause in pauses) {
            val at = (pause * SAMPLE_RATE).toInt()
            sound.fill(0f, at, at + SAMPLE_RATE / 2)
        }
    }

    private fun assertWhole(sound: FloatArray, pieces: List<IntRange>) {
        assertEquals(0, pieces.first().first)
        assertEquals(sound.size - 1, pieces.last().last)
        pieces.zipWithNext { a, b -> assertEquals(a.last + 1, b.first) }
        assertTrue(pieces.all { it.last - it.first + 1 <= LONGEST_PIECE_SECONDS * SAMPLE_RATE })
    }

    @Test
    fun `short sound stays in one piece`() {
        assertEquals(listOf(0 until 20 * SAMPLE_RATE), pieces(tone(20.0)))
        assertEquals(emptyList<IntRange>(), pieces(FloatArray(0)))
    }

    @Test
    fun `cuts fall in the pauses`() {
        val sound = toneWithPauses(45.0, 4.0, 14.0, 29.0)
        val pieces = pieces(sound)
        assertWhole(sound, pieces)
        assertEquals(3, pieces.size)
        val cuts = pieces.drop(1).map { it.first / SAMPLE_RATE.toDouble() }
        assertEquals(14.25, cuts[0], 0.25)
        assertEquals(29.25, cuts[1], 0.25)
    }

    @Test
    fun `sound without a pause is still cut`() {
        val sound = tone(65.0)
        assertWhole(sound, pieces(sound))
    }

    @Test
    fun `the bundled minute is cut where the reader is quiet`() {
        val sound = File("src/main/assets/clips/gettysburg-60s.wav").inputStream().use(::readWav)
        val pieces = pieces(sound)
        assertWhole(sound, pieces)
        for (piece in pieces.drop(1)) {
            val around = sound.copyOfRange(piece.first - SAMPLE_RATE / 20, piece.first + SAMPLE_RATE / 20)
            assertTrue("cut at ${piece.first}", around.all { abs(it) < 0.05f })
        }
    }

    @Test
    fun `quiet sound is raised and loud sound is left alone`() {
        val quiet = FloatArray(100) { if (it % 2 == 0) 0.05f else -0.05f }
        assertEquals(0.3f, raiseQuiet(quiet).max(), 0.001f)
        // Not without limit: near silence stays near silence.
        assertEquals(0.02f, raiseQuiet(floatArrayOf(0.001f)).max(), 0.0001f)
        val loud = floatArrayOf(0.4f, -0.2f)
        assertSame(loud, raiseQuiet(loud))
        val silence = FloatArray(10)
        assertSame(silence, raiseQuiet(silence))
    }
}
