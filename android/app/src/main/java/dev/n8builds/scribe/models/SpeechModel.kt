package dev.n8builds.scribe.models

/**
 * The model that writes notes until the owner picks another one in Settings: the id of one of [SPEECH_MODELS].
 * The speed test on his phone decides whether it stays this one. Nothing else has to change with it.
 */
const val DEFAULT_MODEL = "parakeet-v3-int8"

enum class Role { ENCODER, DECODER, JOINER, WEIGHTS, TOKENS }

/** One file of a model, with the exact size and SHA-256 it must have to be used. */
data class ModelFile(val role: Role, val name: String, val bytes: Long, val sha256: String)

/**
 * A speech model the app can download and run.
 *
 * [repo] and [revision] name one fixed commit on Hugging Face, so the files behind a download cannot change
 * without the checksums here failing.
 */
data class SpeechModel(
    val id: String,
    val name: String,
    val kind: Kind,
    val about: String,
    val credit: String,
    val repo: String,
    val revision: String,
    val files: List<ModelFile>,
) {
    enum class Kind { PARAKEET, WHISPER, STREAMING }

    val bytes: Long = files.sumOf(ModelFile::bytes)

    fun file(role: Role): ModelFile = files.single { it.role == role }

    fun url(file: ModelFile): String = "https://huggingface.co/$repo/resolve/$revision/${file.name}"
}

/** The models of the speed test, in the order they are shown and run. */
val SPEECH_MODELS = listOf(
    SpeechModel(
        id = "parakeet-v3-int8",
        name = "Parakeet v3",
        kind = SpeechModel.Kind.PARAKEET,
        about = "The Parakeet that Scribe has on the PC. 25 languages.",
        credit = "NVIDIA, CC BY 4.0. Converted by the sherpa-onnx project.",
        repo = "csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8",
        revision = "1b9656b62082e659d631466eedad15e7fa75b2e0",
        files = listOf(
            ModelFile(Role.ENCODER, "encoder.int8.onnx", 653_312_901, "75746d7d8c3c386eb12e4a853f97bc821c577f2635aba078777ed3466c5dfd2f"),
            ModelFile(Role.DECODER, "decoder.int8.onnx", 11_845_274, "0222a86147299d4dee90edf95b6d13827edb42ad8b7c9cf0b2582f030937c0b5"),
            ModelFile(Role.JOINER, "joiner.int8.onnx", 6_355_277, "cbd02f3696e9944970111fb439d9c3fd365a80374565f13f2b9c7007d253fc98"),
            ModelFile(Role.TOKENS, "tokens.txt", 93_939, "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d"),
        ),
    ),
    SpeechModel(
        id = "parakeet-redux-int4",
        name = "Parakeet v3, small copy",
        kind = SpeechModel.Kind.PARAKEET,
        about = "The same model squeezed to half the size. New, and less tested.",
        credit = "Moondream, from NVIDIA's model, CC BY 4.0. Converted by the sherpa-onnx project.",
        repo = "csukuangfj/sherpa-onnx-nemo-parakeet-tdt-0.6b-redux-int4",
        revision = "1c67bb26a4625f3167c2e6fc16394cba227151a3",
        files = listOf(
            ModelFile(Role.ENCODER, "encoder.int4.onnx", 41_929_245, "cb828d8fafdaa1cc6d1778bc3f2749bd537a84c4203f461abe703f5cc246f0ee"),
            // The encoder finds this one by its name, in the same folder.
            ModelFile(Role.WEIGHTS, "encoder.int4.weights", 328_192_000, "5fbbdc7f17fc2ef4895210425a656472b9015afd66183a3dab6822219def1a91"),
            ModelFile(Role.DECODER, "decoder.int8.onnx", 11_845_274, "208eb17e9580245ee596a467045e5bd013e4a4225df30f53b801743406223453"),
            ModelFile(Role.JOINER, "joiner.int8.onnx", 6_355_277, "b37a7e10c1747684caba81f4209068a9dc8427f80ba4a180b9d9b05d045d2e40"),
            ModelFile(Role.TOKENS, "tokens.txt", 93_939, "d58544679ea4bc6ac563d1f545eb7d474bd6cfa467f0a6e2c1dc1c7d37e3c35d"),
        ),
    ),
    SpeechModel(
        id = "whisper-base-en-int8",
        name = "Whisper base",
        kind = SpeechModel.Kind.WHISPER,
        about = "English only.",
        credit = "OpenAI, MIT. Converted by the sherpa-onnx project.",
        repo = "csukuangfj/sherpa-onnx-whisper-base.en",
        revision = "59eea950fc76df2453efb57e6c0fd334548e8ffe",
        files = listOf(
            ModelFile(Role.ENCODER, "base.en-encoder.int8.onnx", 29_120_534, "ef6b936f4c9b1d90a3b68634b60c4ed8576b26172b33c2535ec0e933c9edb823"),
            ModelFile(Role.DECODER, "base.en-decoder.int8.onnx", 130_669_978, "f7162ad6db2dbef16cfaeaa7f945b9d7dd9c1b8d472f6aca82f2273d185e4d41"),
            ModelFile(Role.TOKENS, "base.en-tokens.txt", 835_554, "306cd27f03c1a714eca7108e03d66b7dc042abe8c258b44c199a7ed9838dd930"),
        ),
    ),
    SpeechModel(
        id = "whisper-small-en-int8",
        name = "Whisper small",
        kind = SpeechModel.Kind.WHISPER,
        about = "English only. More careful than base, and slower.",
        credit = "OpenAI, MIT. Converted by the sherpa-onnx project.",
        repo = "csukuangfj/sherpa-onnx-whisper-small.en",
        revision = "d9533f69affd85061aee349af7fea5cb2996dbbe",
        files = listOf(
            ModelFile(Role.ENCODER, "small.en-encoder.int8.onnx", 112_442_483, "8bdac288f369aa94ee2194059238c465ed82ea9d47ee8fa4a8c0a891873e462f"),
            ModelFile(Role.DECODER, "small.en-decoder.int8.onnx", 262_223_042, "710ccf890e10f3faa15f51ec346081a2723c9f3adb6e4da81c6573a5a6f877fb"),
            ModelFile(Role.TOKENS, "small.en-tokens.txt", 835_554, "306cd27f03c1a714eca7108e03d66b7dc042abe8c258b44c199a7ed9838dd930"),
        ),
    ),
    SpeechModel(
        id = "kroko-streaming-en",
        name = "Kroko",
        kind = SpeechModel.Kind.STREAMING,
        about = "English only. Small, and can write while you speak.",
        credit = "Kroko (Banafo) community model, CC BY-SA. Converted by the sherpa-onnx project.",
        repo = "csukuangfj/sherpa-onnx-streaming-zipformer-en-kroko-2025-08-06",
        revision = "572aaf4e2e0c603c3fc2a574d096e755a178faa1",
        files = listOf(
            ModelFile(Role.ENCODER, "encoder.onnx", 70_092_599, "d4881c57449d581e0770fd53fa66c2fdc6cd167d92ece7c715e603defc96d9d4"),
            ModelFile(Role.DECODER, "decoder.onnx", 617_488, "455ba38466fce8d5a57e7db68a323b684079ca4d9e1dd93a740d9b2429aae3b1"),
            ModelFile(Role.JOINER, "joiner.onnx", 336_817, "d406f616736350e2a7df3e39398b78eb2fc1a2ca6973a19d3853fa3227e25b52"),
            ModelFile(Role.TOKENS, "tokens.txt", 6_310, "396dbeb5f4858875690716084f54e90d339679d0ba3e6b5b584f3d7589254d2d"),
        ),
    ),
)
