package dev.n8builds.scribe.transcribe

import com.k2fsa.sherpa.onnx.OfflineModelConfig
import com.k2fsa.sherpa.onnx.OfflineRecognizer
import com.k2fsa.sherpa.onnx.OfflineRecognizerConfig
import com.k2fsa.sherpa.onnx.OfflineTransducerModelConfig
import com.k2fsa.sherpa.onnx.OfflineWhisperModelConfig
import com.k2fsa.sherpa.onnx.OnlineModelConfig
import com.k2fsa.sherpa.onnx.OnlineRecognizer
import com.k2fsa.sherpa.onnx.OnlineRecognizerConfig
import com.k2fsa.sherpa.onnx.OnlineTransducerModelConfig
import dev.n8builds.scribe.audio.SAMPLE_RATE
import dev.n8builds.scribe.audio.Sound
import dev.n8builds.scribe.models.Role
import dev.n8builds.scribe.models.SpeechModel
import java.io.File

/** One thread for each of the four fast cores of the phones this is for (the Snapdragon 865 has four of eight). */
const val SPEECH_THREADS = 4

/** Loads [model] from [folder], where the model store put its files. */
fun openTranscriber(model: SpeechModel, folder: File): Transcriber {
    val path = { role: Role -> File(folder, model.file(role).name).path }
    return when (model.kind) {
        SpeechModel.Kind.PARAKEET -> OfflineTranscriber(
            OfflineModelConfig(
                transducer = OfflineTransducerModelConfig(path(Role.ENCODER), path(Role.DECODER), path(Role.JOINER)),
                tokens = path(Role.TOKENS),
                modelType = "nemo_transducer",
                numThreads = SPEECH_THREADS,
                provider = "cpu:" + smallMemorySettings(folder).path,
            ),
        )
        SpeechModel.Kind.WHISPER -> OfflineTranscriber(
            OfflineModelConfig(
                whisper = OfflineWhisperModelConfig(encoder = path(Role.ENCODER), decoder = path(Role.DECODER)),
                tokens = path(Role.TOKENS),
                modelType = "whisper",
                numThreads = SPEECH_THREADS,
            ),
        )
        SpeechModel.Kind.STREAMING -> StreamingTranscriber(
            OnlineModelConfig(
                transducer = OnlineTransducerModelConfig(path(Role.ENCODER), path(Role.DECODER), path(Role.JOINER)),
                tokens = path(Role.TOKENS),
                modelType = "zipformer2",
                numThreads = SPEECH_THREADS,
            ),
        )
    }
}

/**
 * The library's makers measured 1.0 to 1.1 GB instead of 1.9 GB for Parakeet with this ONNX Runtime setting, at
 * the same speed (scripts/nemo/parakeet-tdt-0.6b-v3/README.md in their repo): without it the runtime keeps a
 * second, rearranged copy of the weights.
 */
private fun smallMemorySettings(folder: File): File =
    File(folder, "ort.config").apply { writeText("SessionConfig.session.disable_prepacking=1\n") }

/** Models that take a whole piece at once. */
private class OfflineTranscriber(config: OfflineModelConfig) : Transcriber {
    private val recognizer = OfflineRecognizer(config = OfflineRecognizerConfig(modelConfig = config))

    override fun transcribe(sound: Sound, from: Int, onPart: (text: String?, to: Int) -> Unit) {
        val raised = raiseQuiet(sound)
        for (piece in pieces(raised, from)) {
            val stream = recognizer.createStream()
            try {
                stream.acceptWaveform(raised.read(piece.first, piece.length), SAMPLE_RATE)
                recognizer.decode(stream)
                onPart(recognizer.getResult(stream).text, piece.last + 1)
            } finally {
                stream.release()
            }
        }
    }

    override fun close() = recognizer.release()
}

/** Models made to run while somebody speaks. Here they get the finished sound, as fast as they can take it. */
private class StreamingTranscriber(config: OnlineModelConfig) : Transcriber {
    private val recognizer = OnlineRecognizer(config = OnlineRecognizerConfig(modelConfig = config, enableEndpoint = false))

    override fun transcribe(sound: Sound, from: Int, onPart: (text: String?, to: Int) -> Unit) {
        val raised = raiseQuiet(sound)
        val stream = recognizer.createStream()
        try {
            for (piece in pieces(raised, from)) {
                stream.acceptWaveform(raised.read(piece.first, piece.length), SAMPLE_RATE)
                while (recognizer.isReady(stream)) recognizer.decode(stream)
                onPart(null, piece.last + 1)
            }
            // The model looks ahead a little; without this silence it drops the last word.
            stream.acceptWaveform(FloatArray(SAMPLE_RATE * 2 / 3), SAMPLE_RATE)
            stream.inputFinished()
            while (recognizer.isReady(stream)) recognizer.decode(stream)
            onPart(recognizer.getResult(stream).text, raised.size)
        } finally {
            stream.release()
        }
    }

    override fun close() = recognizer.release()
}
