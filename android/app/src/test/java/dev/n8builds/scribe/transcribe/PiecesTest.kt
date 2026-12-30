package dev.n8builds.scribe.transcribe

import dev.n8builds.scribe.audio.SAMPLE_RATE
import dev.n8builds.scribe.audio.Samples
import dev.n8builds.scribe.audio.Sound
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

    private fun cut(sound: FloatArray) = pieces(Samples(sound)).toList()

    private fun assertWhole(sound: FloatArray, pieces: List<IntRange>) {
        assertEquals(0, pieces.first().first)
        assertEquals(sound.size - 1, pieces.last().last)
        pieces.zipWithNext { a, b -> assertEquals(a.last + 1, b.first) }
        assertTrue(pieces.all { it.last - it.first + 1 <= LONGEST_PIECE_SECONDS * SAMPLE_RATE })
    }

    @Test
    fun `short sound stays in one piece`() {
        assertEquals(listOf(0 until 20 * SAMPLE_RATE), cut(tone(20.0)))
        assertEquals(emptyList<IntRange>(), cut(FloatArray(0)))
    }

    @Test
    fun `cuts fall in the pauses`() {
        val sound = toneWithPauses(45.0, 4.0, 14.0, 29.0)
        val pieces = cut(sound)
        assertWhole(sound, pieces)
        assertEquals(3, pieces.size)
        val cuts = pieces.drop(1).map { it.first / SAMPLE_RATE.toDouble() }
        assertEquals(14.25, cuts[0], 0.25)
        assertEquals(29.25, cuts[1], 0.25)
    }

    @Test
    fun `sound without a pause is still cut`() {
        val sound = tone(65.0)
        assertWhole(sound, cut(sound))
    }

    @Test
    fun `the bundled minute is cut where the reader is quiet`() {
        val sound = File("src/main/assets/clips/gettysburg-60s.wav").inputStream().use(::readWav)
        val pieces = cut(sound)
        assertWhole(sound, pieces)
        for (piece in pieces.drop(1)) {
            val around = sound.copyOfRange(piece.first - SAMPLE_RATE / 20, piece.first + SAMPLE_RATE / 20)
            assertTrue("cut at ${piece.first}", around.all { abs(it) < 0.05f })
        }
    }

    @Test
    fun `the rest of a sound is cut as it would have been`() {
        val sound = toneWithPauses(65.0, 14.0, 29.0, 43.0)
        val all = cut(sound)
        for (done in 1..all.size) {
            val from = all.getOrNull(done)?.first ?: sound.size
            assertEquals(all.drop(done), pieces(Samples(sound), from).toList())
        }
    }

    @Test
    fun `an hour of sound is never read at once`() {
        var most = 0
        val hour = object : Sound {
            override val size = 3600 * SAMPLE_RATE
            override fun read(from: Int, count: Int): FloatArray {
                most = maxOf(most, count)
                return FloatArray(count) { 0.01f }
            }
        }
        assertEquals(hour.size - 1, pieces(raiseQuiet(hour)).last().last)
        assertTrue("$most samples", most <= LONGEST_PIECE_SECONDS * SAMPLE_RATE)
    }

    @Test
    fun `quiet sound is raised and loud sound is left alone`() {
        fun loudest(sound: Sound) = sound.read(0, sound.size).max()
        val quiet = Samples(FloatArray(100) { if (it % 2 == 0) 0.05f else -0.05f })
        assertEquals(0.3f, loudest(raiseQuiet(quiet)), 0.001f)
        // Not without limit: near silence stays near silence.
        assertEquals(0.02f, loudest(raiseQuiet(Samples(floatArrayOf(0.001f)))), 0.0001f)
        val loud = Samples(floatArrayOf(0.4f, -0.2f))
        assertSame(loud, raiseQuiet(loud))
        val silence = Samples(FloatArray(10))
        assertSame(silence, raiseQuiet(silence))
    }

    @Test
    fun `the parts of a text are joined with one space`() {
        assertEquals("One. Two.", joinParts(listOf(" One.", "", " ", "Two. ")))
        assertEquals("", joinParts(listOf("", " ")))
    }
}
