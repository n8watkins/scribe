package dev.n8builds.scribe.audio

import java.io.Closeable
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.io.RandomAccessFile
import java.nio.ByteBuffer
import java.nio.ByteOrder

/** All sound in the app is 16 kHz, one channel, 16-bit: what every speech model here takes. */
const val SAMPLE_RATE = 16_000

private const val HEADER_BYTES = 44

/**
 * Writes a recording to disk while it is spoken.
 *
 * The header is brought up to date about once a second and the data is pushed to the disk with it, so if the
 * app or the phone stops, everything up to the last second is a normal, playable file.
 */
class WavWriter(file: File) : Closeable {
    private val out = RandomAccessFile(file, "rw")
    private var dataBytes = 0L
    private var savedBytes = 0L

    val samples: Long get() = dataBytes / 2

    init {
        out.setLength(0)
        out.write(header(0))
    }

    fun write(pcm: ShortArray, count: Int) {
        val bytes = ByteBuffer.allocate(count * 2).order(ByteOrder.LITTLE_ENDIAN)
        bytes.asShortBuffer().put(pcm, 0, count)
        out.write(bytes.array())
        dataBytes += count * 2
        if (dataBytes - savedBytes >= SAMPLE_RATE * 2) save()
    }

    private fun save() {
        out.seek(0)
        out.write(header(dataBytes))
        out.seek(HEADER_BYTES + dataBytes)
        out.channel.force(false)
        savedBytes = dataBytes
    }

    override fun close() {
        out.use { save() }
    }
}

private fun header(dataBytes: Long): ByteArray =
    ByteBuffer.allocate(HEADER_BYTES).order(ByteOrder.LITTLE_ENDIAN).apply {
        put("RIFF".toByteArray())
        putInt((dataBytes + HEADER_BYTES - 8).toInt())
        put("WAVEfmt ".toByteArray())
        putInt(16)
        putShort(1) // PCM
        putShort(1) // one channel
        putInt(SAMPLE_RATE)
        putInt(SAMPLE_RATE * 2)
        putShort(2)
        putShort(16)
        put("data".toByteArray())
        putInt(dataBytes.toInt())
    }.array()

/**
 * Makes a file whose [WavWriter] was cut off a normal one, which any player opens. Returns how many seconds of
 * sound it has, 0 when it has none.
 */
fun mendWav(file: File): Double {
    val dataBytes = (file.length() - HEADER_BYTES).coerceAtLeast(0) / 2 * 2
    if (dataBytes == 0L) return 0.0
    RandomAccessFile(file, "rw").use {
        it.write(header(dataBytes))
        it.channel.force(false)
    }
    return dataBytes / 2.0 / SAMPLE_RATE
}

/** Sound of any length, read in parts, so that an hour of it never has to fit in memory. Samples are from -1 to 1. */
interface Sound {
    val size: Int
    fun read(from: Int, count: Int): FloatArray
}

class Samples(private val all: FloatArray) : Sound {
    override val size: Int get() = all.size
    override fun read(from: Int, count: Int): FloatArray = all.copyOfRange(from, from + count)
}

/** A file of [WavWriter]'s, finished or not. */
class WavSound(file: File) : Sound, Closeable {
    private val input = RandomAccessFile(file, "r")

    override val size: Int = ((input.length() - HEADER_BYTES) / 2).coerceIn(0, Int.MAX_VALUE.toLong()).toInt()

    init {
        // All of the header but its two sizes, which a cut-off file has not brought up to date.
        val expected = header(0)
        val start = ByteArray(HEADER_BYTES)
        val ours = input.length() >= HEADER_BYTES && input.read(start) == HEADER_BYTES &&
            start.indices.all { it in 4..7 || it in 40..43 || start[it] == expected[it] }
        if (!ours) {
            input.close()
            throw IOException("Not a recording of Scribe's")
        }
    }

    override fun read(from: Int, count: Int): FloatArray {
        val bytes = ByteArray(count * 2)
        input.seek(HEADER_BYTES + from * 2L)
        input.readFully(bytes)
        val samples = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN).asShortBuffer()
        return FloatArray(count) { samples[it] / 32768f }
    }

    override fun close() = input.close()
}

/**
 * Reads a 16 kHz, one-channel, 16-bit WAV file as samples from -1 to 1, also one that [WavWriter] could not
 * finish because the app or the phone stopped.
 */
fun readWav(input: InputStream): FloatArray {
    val all = ByteBuffer.wrap(input.readBytes()).order(ByteOrder.LITTLE_ENDIAN)
    if (all.remaining() < 12 || all.tag() != "RIFF") throw IOException("Not a WAV file")
    all.int
    if (all.tag() != "WAVE") throw IOException("Not a WAV file")
    var formatSeen = false
    while (all.remaining() >= 8) {
        val tag = all.tag()
        val size = all.int.toLong() and 0xffffffffL
        val body = all.position()
        when (tag) {
            "fmt " -> {
                if (all.remaining() < 16) throw IOException("Broken WAV file")
                val format = all.short.toInt()
                val channels = all.short.toInt()
                val rate = all.int
                all.position(body + 14)
                val bits = all.short.toInt()
                if (format != 1 || channels != 1 || rate != SAMPLE_RATE || bits != 16) {
                    throw IOException("Expected 16 kHz mono 16-bit sound, got $rate Hz, $channels channels, $bits bits")
                }
                formatSeen = true
            }
            "data" -> {
                if (!formatSeen) throw IOException("Broken WAV file")
                // 0 is a recording cut off in its first second, before its header was brought up to date.
                val left = all.remaining().toLong()
                val bytes = if (size == 0L) left else minOf(size, left)
                return FloatArray((bytes / 2).toInt()) { all.short / 32768f }
            }
        }
        val next = body + size + (size and 1)
        if (next > all.limit()) break
        all.position(next.toInt())
    }
    throw IOException("The WAV file has no sound in it")
}

private fun ByteBuffer.tag(): String = String(ByteArray(4).also(::get), Charsets.ISO_8859_1)
