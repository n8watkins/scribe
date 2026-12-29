package dev.n8builds.scribe.transcribe

/** Turns speech into text on this phone. Creating one loads the model, which takes seconds and much memory. */
interface Transcriber : AutoCloseable {
    /** [samples]: 16 kHz, one channel, from -1 to 1, any length. Blocks until the text is ready. */
    fun transcribe(samples: FloatArray): String
}
