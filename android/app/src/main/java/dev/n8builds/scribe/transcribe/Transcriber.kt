package dev.n8builds.scribe.transcribe

import dev.n8builds.scribe.audio.Sound

/** Turns speech into text on this phone. Creating one loads the model, which takes seconds and much memory. */
interface Transcriber : AutoCloseable {
    /**
     * Writes down [sound], which may be of any length, without its first [from] samples. Blocks until all of it is
     * done, and calls [onPart] on the way with the next part of the text, which may be empty, and the sample it goes up
     * to. The text is null while a model keeps it to itself until the end.
     */
    fun transcribe(sound: Sound, from: Int = 0, onPart: (text: String?, to: Int) -> Unit)
}

/** The whole text at once. */
fun Transcriber.transcribe(sound: Sound): String {
    val parts = mutableListOf<String>()
    transcribe(sound) { text, _ -> if (text != null) parts += text }
    return joinParts(parts)
}

fun joinParts(parts: List<String>): String =
    parts.map(String::trim).filter(String::isNotEmpty).joinToString(" ")
