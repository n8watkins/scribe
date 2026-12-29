package dev.n8builds.scribe.speedtest

import android.os.Bundle

/**
 * One model on one clip, measured in a process of its own.
 *
 * Cold is [loadSeconds] + [firstSeconds]: the first note after the app was closed. Warm is [secondSeconds]: the
 * same clip again with the model still loaded.
 */
data class Measurement(
    val loadSeconds: Double,
    val firstSeconds: Double,
    val secondSeconds: Double,
    /** The most memory the process ever had, model files it only has open included. */
    val peakMb: Int,
    /** The most of it that was the process's own, which Android cannot take back without ending it. */
    val peakOwnMb: Int,
    /** The processor cores Android let the process use, such as "0-7". */
    val cores: String,
    val text: String,
) {
    val coldSeconds: Double get() = loadSeconds + firstSeconds

    fun toBundle() = Bundle().apply {
        putDouble("load", loadSeconds)
        putDouble("first", firstSeconds)
        putDouble("second", secondSeconds)
        putInt("peak", peakMb)
        putInt("own", peakOwnMb)
        putString("cores", cores)
        putString("text", text)
    }

    companion object {
        fun from(bundle: Bundle) = Measurement(
            loadSeconds = bundle.getDouble("load"),
            firstSeconds = bundle.getDouble("first"),
            secondSeconds = bundle.getDouble("second"),
            peakMb = bundle.getInt("peak"),
            peakOwnMb = bundle.getInt("own"),
            cores = bundle.getString("cores").orEmpty(),
            text = bundle.getString("text").orEmpty(),
        )
    }
}

/** How hot the phone said it was: Android's thermal status (0 to 6) and the battery's temperature. */
data class Heat(val status: Int, val batteryCelsius: Double?)

/** What one run of a model on a clip came to. */
data class RunResult(
    val modelName: String,
    val clipName: String,
    val clipSeconds: Double,
    val clipBundled: Boolean,
    val before: Heat,
    /** The highest thermal status during the run. */
    val hottestStatus: Int,
    val after: Heat,
    val outcome: Outcome,
)

sealed interface Outcome {
    data class Done(val measurement: Measurement) : Outcome

    /** [reason] is in plain words. */
    data class Failed(val reason: String) : Outcome
}
