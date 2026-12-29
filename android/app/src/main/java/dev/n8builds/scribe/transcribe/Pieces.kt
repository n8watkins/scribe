package dev.n8builds.scribe.transcribe

import dev.n8builds.scribe.audio.SAMPLE_RATE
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
 * together are exactly the sound that came in.
 */
fun pieces(samples: FloatArray): List<IntRange> {
    val longest = LONGEST_PIECE_SECONDS * SAMPLE_RATE
    val pieces = mutableListOf<IntRange>()
    var start = 0
    while (samples.size - start > longest) {
        val cut = quietest(samples, start + SHORTEST_PIECE_SECONDS * SAMPLE_RATE, start + longest)
        pieces += start until cut
        start = cut
    }
    if (start < samples.size) pieces += start until samples.size
    return pieces
}

/** The middle of the quietest [PAUSE_SAMPLES] between [from] and [until]. */
private fun quietest(samples: FloatArray, from: Int, until: Int): Int {
    var energy = 0.0
    for (i in from until from + PAUSE_SAMPLES) energy += samples[i] * samples[i]
    var best = energy
    var bestAt = from
    var at = from
    while (at + STEP_SAMPLES + PAUSE_SAMPLES <= until) {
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
fun raiseQuiet(samples: FloatArray): FloatArray {
    val peak = samples.maxOfOrNull { abs(it) } ?: 0f
    if (peak == 0f || peak >= QUIET_PEAK) return samples
    val gain = min(QUIET_PEAK / peak, MOST_GAIN)
    return FloatArray(samples.size) { samples[it] * gain }
}
