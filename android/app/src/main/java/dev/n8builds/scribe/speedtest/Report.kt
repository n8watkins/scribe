package dev.n8builds.scribe.speedtest

import java.util.Locale

/** What the copied text says about the phone: its model, never anything that tells one phone from another. */
data class Phone(
    val model: String,
    val chip: String,
    val android: String,
    val memoryMb: Int,
    /** Whether Android has a speech recognizer of its own that works without the network. Null before Android 12. */
    val ownRecognizer: Boolean?,
)

/**
 * The text of the Copy results button.
 *
 * What a model wrote is in it only for the clips that come with the app. A recording of the owner's is there as
 * its length and nothing else.
 */
fun report(phone: Phone, app: String, library: String, threads: Int, results: List<RunResult>): String = buildString {
    appendLine("Scribe speed test")
    appendLine("Phone: ${phone.model}, ${phone.chip}, Android ${phone.android}, ${phone.memoryMb} MB memory")
    appendLine("App: $app, $library, $threads threads")
    appendLine("Android's own offline recognizer: ${recognizerWords(phone.ownRecognizer)}")
    for (result in results) {
        appendLine()
        appendLine("${result.modelName} | ${if (result.clipBundled) result.clipName else "Own recording"} (${seconds(result.clipSeconds)})")
        when (val outcome = result.outcome) {
            is Outcome.Failed -> appendLine("FAILED: ${outcome.reason}")
            is Outcome.Done -> {
                val m = outcome.measurement
                appendLine("Cold: ${seconds(m.coldSeconds)} (load ${seconds(m.loadSeconds)} + text ${seconds(m.firstSeconds)})")
                appendLine("Warm: ${seconds(m.secondSeconds)} (${timesFaster(result.clipSeconds, m.secondSeconds)})")
                appendLine("Peak memory: ${memoryWords(m)}")
                appendLine("Cores: ${m.cores}")
            }
        }
        appendLine("Heat: ${heatWords(result)}")
        if (outcome(result) != null && result.clipBundled) appendLine("Text: ${outcome(result)?.text}")
    }
}.trimEnd()

private fun outcome(result: RunResult) = (result.outcome as? Outcome.Done)?.measurement

fun recognizerWords(available: Boolean?): String = when (available) {
    true -> "yes"
    false -> "no"
    null -> "not before Android 12"
}

fun seconds(value: Double): String = String.format(Locale.US, "%.1f s", value)

/** The rest is files the phone can drop from memory and read again. */
fun memoryWords(m: Measurement): String = "${m.peakMb} MB, ${m.peakOwnMb} MB of which the phone cannot free"

fun timesFaster(clipSeconds: Double, seconds: Double): String =
    if (seconds <= 0) "too fast to time" else String.format(Locale.US, "%.1f times as fast as speech", clipSeconds / seconds)

fun heatWords(result: RunResult): String {
    val battery = listOf(result.before, result.after).map { heat ->
        heat.batteryCelsius?.let { String.format(Locale.US, "%.1f", it) } ?: "?"
    }
    return "${thermalWord(result.hottestStatus)} at most, battery ${battery[0]} to ${battery[1]} C"
}

/** Android's names for its thermal status (PowerManager.THERMAL_STATUS_*). From "moderate" on it slows the phone. */
fun thermalWord(status: Int): String = when (status) {
    0 -> "not hot"
    1 -> "warm (light)"
    2 -> "hot (moderate)"
    3 -> "very hot (severe)"
    4 -> "critical"
    5 -> "emergency"
    6 -> "shutting down"
    else -> "unknown ($status)"
}
