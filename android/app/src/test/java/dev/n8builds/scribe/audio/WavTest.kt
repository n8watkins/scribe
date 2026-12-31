package dev.n8builds.scribe.audio

import java.io.File
import java.io.IOException
import java.io.RandomAccessFile
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class WavTest {
    @get:Rule
    val folder = TemporaryFolder()

    private fun tenth(value: Short) = ShortArray(SAMPLE_RATE / 10) { value }

    private fun read(file: File) = file.inputStream().use(::readWav)

    @Test
    fun `what is written comes back`() {
        val file = folder.newFile()
        WavWriter(file).use { it.write(shortArrayOf(0, 16384, -32768, 99), 3) }
        assertEquals(listOf(0f, 0.5f, -1f), read(file).toList())
    }

    @Test
    fun `a recording that was never finished keeps all but its last second`() {
        val file = folder.newFile()
        val cutOff = WavWriter(file)
        repeat(25) { cutOff.write(tenth(1000), SAMPLE_RATE / 10) }
        // Not closed: the app was ended here.
        val seconds = read(file).size / SAMPLE_RATE.toDouble()
        assertTrue("$seconds seconds", seconds in 1.5..2.5)
    }

    @Test
    fun `a recording cut off in its first second is read to the end of the file`() {
        val file = folder.newFile()
        WavWriter(file).write(tenth(1000), SAMPLE_RATE / 10)
        assertEquals(SAMPLE_RATE / 10, read(file).size)
    }

    @Test
    fun `a header that promises more sound than there is does not matter`() {
        val file = folder.newFile()
        WavWriter(file).use { it.write(tenth(1000), SAMPLE_RATE / 10) }
        RandomAccessFile(file, "rw").use { it.setLength(44 + 101) }
        assertEquals(50, read(file).size)
    }

    @Test
    fun `other sound formats are refused`() {
        val file = folder.newFile()
        WavWriter(file).use { it.write(tenth(1000), SAMPLE_RATE / 10) }
        RandomAccessFile(file, "rw").use {
            it.seek(22)
            it.write(2)
        }
        assertThrows(IOException::class.java) { read(file) }
        assertThrows(IOException::class.java) { readWav("not a sound file".byteInputStream()) }
        assertThrows(IOException::class.java) { readWav("".byteInputStream()) }
    }

    @Test
    fun `mending makes a cut-off recording a file any player opens`() {
        val file = folder.newFile()
        val cutOff = WavWriter(file)
        repeat(25) { cutOff.write(tenth(1000), SAMPLE_RATE / 10) }
        // The phone stopped in the middle of a sample.
        RandomAccessFile(file, "rw").use { it.setLength(it.length() - 1) }
        assertEquals(2.5, mendWav(file), 0.001)
        assertEquals(2.5, read(file).size / SAMPLE_RATE.toDouble(), 0.001)
        assertEquals(0.0, mendWav(folder.newFile()), 0.0)
    }

    @Test
    fun `a long recording is read in parts, finished or not`() {
        val file = folder.newFile()
        val writer = WavWriter(file)
        writer.write(ShortArray(1000) { (it * 32).toShort() }, 1000)
        WavSound(file).use {
            assertEquals(1000, it.size)
            assertEquals(listOf(500 * 32 / 32768f, 501 * 32 / 32768f), it.read(500, 2).toList())
        }
        writer.close()
        WavSound(file).use { assertEquals(read(file).toList(), it.read(0, it.size).toList()) }
        val other = folder.newFile().apply { writeText("not a sound file, but longer than the header of one") }
        assertThrows(IOException::class.java) { WavSound(other) }
    }

    @Test
    fun `the clips that come with the app are as long as they say`() {
        val seconds = { name: String -> read(File("src/main/assets/clips/$name")).size / SAMPLE_RATE.toDouble() }
        assertEquals(11.0, seconds("kennedy-11s.wav"), 0.05)
        assertEquals(59.85, seconds("gettysburg-60s.wav"), 0.05)
    }
}
