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
    fun `the clips that come with the app are as long as they say`() {
        val seconds = { name: String -> read(File("src/main/assets/clips/$name")).size / SAMPLE_RATE.toDouble() }
        assertEquals(11.0, seconds("kennedy-11s.wav"), 0.05)
        assertEquals(59.85, seconds("gettysburg-60s.wav"), 0.05)
    }
}
