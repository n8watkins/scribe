package dev.n8builds.scribe.transcribe

import dev.n8builds.scribe.audio.SAMPLE_RATE
import dev.n8builds.scribe.audio.Sound
import kotlin.math.abs
import kotlin.math.min

/** Whisper takes at most 30 seconds at a time, and Parakeet's memory grows with the length of a piece. */
const val LONGEST_PIECE_SECONDS = 20
private const val SHORTEST_PIECE_SECONDS = 10
private const val PAUSE_SAMPLES = SAMPLE_RATE * 3 / 10
private const val STEP_SAMPLES = SAMPLE_RATE / 100

/** Below this peak a recording is raised before the models hear it. */
private const val QUIET_PEAK = 0.3f
private const val MOST_GAIN = 20f

/**
 * Cuts sound into pieces of at most [LONGEST_PIECE_SECONDS], each cut in the middle of the quietest 0.3 seconds
 * between 10 and 20 seconds into the piece, so that a cut falls in a pause and not in a word. The pieces
 * together are exactly the sound that came in, without its first [from] samples.
 */
fun pieces(sound: Sound, from: Int = 0): Sequence<IntRange> = sequence {
    val longest = LONGEST_PIECE_SECONDS * SAMPLE_RATE
    val shortest = SHORTEST_PIECE_SECONDS * SAMPLE_RATE
    var start = from
    while (sound.size - start > longest) {
        val cut = start + shortest + quietest(sound.read(start + shortest, longest - shortest))
        yield(start until cut)
        start = cut
    }
    if (start < sound.size) yield(start until sound.size)
}

internal val IntRange.length: Int get() = last - first + 1

/** The middle of the quietest [PAUSE_SAMPLES] in [samples]. */
private fun quietest(samples: FloatArray): Int {
    var energy = 0.0
    for (i in 0 until PAUSE_SAMPLES) energy += samples[i] * samples[i]
    var best = energy
    var bestAt = 0
    var at = 0
    while (at + STEP_SAMPLES + PAUSE_SAMPLES <= samples.size) {
        for (i in at until at + STEP_SAMPLES) energy -= samples[i] * samples[i]
        for (i in at + PAUSE_SAMPLES until at + PAUSE_SAMPLES + STEP_SAMPLES) energy += samples[i] * samples[i]
        at += STEP_SAMPLES
        if (energy < best) {
            best = energy
            bestAt = at
        }
    }
    return bestAt + PAUSE_SAMPLES / 2
}

/**
 * Raises a quiet recording. Parakeet can return nothing at all for quiet sound
 * (https://github.com/k2-fsa/sherpa-onnx/issues/4024), which would look like a bad model.
 */
fun raiseQuiet(sound: Sound): Sound {
    val step = SAMPLE_RATE * 10
    var peak = 0f
    for (from in 0 until sound.size step step) {
        for (sample in sound.read(from, min(step, sound.size - from))) peak = maxOf(peak, abs(sample))
    }
    if (peak == 0f || peak >= QUIET_PEAK) return sound
    val gain = min(QUIET_PEAK / peak, MOST_GAIN)
    return object : Sound {
        override val size: Int get() = sound.size
        override fun read(from: Int, count: Int): FloatArray =
            sound.read(from, count).also { for (i in it.indices) it[i] *= gain }
    }
}
