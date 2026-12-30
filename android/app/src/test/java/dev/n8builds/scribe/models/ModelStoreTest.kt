package dev.n8builds.scribe.models

import java.io.File
import java.io.IOException
import java.security.MessageDigest
import java.util.concurrent.CancellationException
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder

class ModelStoreTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val encoder = ByteArray(300_000) { (it * 31).toByte() }
    private val tokens = "a 0\nb 1\n".toByteArray()

    private fun file(role: Role, name: String, content: ByteArray) = ModelFile(
        role, name, content.size.toLong(),
        MessageDigest.getInstance("SHA-256").digest(content).joinToString("") { "%02x".format(it) },
    )

    private val model = SpeechModel(
        id = "test", name = "Test", kind = SpeechModel.Kind.WHISPER, about = "", credit = "",
        repo = "someone/something", revision = "0123456789abcdef",
        files = listOf(file(Role.ENCODER, "encoder.onnx", encoder), file(Role.TOKENS, "tokens.txt", tokens)),
    )

    /** A server with these files, which writes down what it was asked. */
    private inner class Server(
        var encoderContent: ByteArray = encoder,
        var ranges: Boolean = true,
        var sendsAtMost: Int = Int.MAX_VALUE,
    ) : Fetcher {
        val asked = mutableListOf<Pair<String, Long>>()

        override fun open(url: String, from: Long): Fetched {
            asked += url.substringAfterLast('/') to from
            val content = if (url.endsWith("tokens.txt")) tokens else encoderContent
            val start = if (ranges) from.toInt() else 0
            val rest = content.copyOfRange(start, content.size)
            return Fetched(start.toLong(), rest.copyOf(minOf(rest.size, sendsAtMost)).inputStream())
        }
    }

    private fun store(server: Fetcher) = ModelStore(folder.root, server)

    private fun files() = File(folder.root, "test-01234567").list().orEmpty().sorted()

    @Test
    fun `a download puts the whole model in its folder`() {
        val server = Server()
        val store = store(server)
        val progress = mutableListOf<Long>()
        assertFalse(store.isInstalled(model))
        store.download(model, progress::add)
        assertTrue(store.isInstalled(model))
        assertEquals(listOf("encoder.onnx", "tokens.txt"), files())
        assertEquals(encoder.toList(), File(store.folder(model), "encoder.onnx").readBytes().toList())
        assertEquals(0L, progress.first())
        assertEquals(model.bytes, progress.last())
        assertEquals(progress.sorted(), progress)

        server.asked.clear()
        store.download(model) {}
        assertEquals("nothing is asked for twice", emptyList<Any>(), server.asked)

        store.delete(model)
        assertFalse(store.isInstalled(model))
    }

    @Test
    fun `a download that was stopped carries on where it was`() {
        val server = Server()
        val store = store(server)
        assertThrows(CancellationException::class.java) {
            store.download(model) { if (it >= 100_000) throw CancellationException() }
        }
        assertFalse(store.isInstalled(model))
        val arrived = File(store.folder(model), "encoder.onnx.part").length()
        assertTrue("$arrived bytes", arrived in 100_000 until 300_000)

        server.asked.clear()
        store.download(model) {}
        assertTrue(store.isInstalled(model))
        assertEquals("encoder.onnx" to arrived, server.asked.first())
    }

    @Test
    fun `a server that starts again from the beginning is fine too`() {
        val server = Server(sendsAtMost = 120_000)
        val store = store(server)
        assertThrows(IOException::class.java) { store.download(model) {} }
        server.sendsAtMost = Int.MAX_VALUE
        server.ranges = false
        store.download(model) {}
        assertTrue(store.isInstalled(model))
    }

    @Test
    fun `a file that is not the pinned one is deleted`() {
        for (wrong in listOf(encoder.copyOf().also { it[5]++ }, encoder + 1)) {
            val store = store(Server(encoderContent = wrong))
            assertThrows(IOException::class.java) { store.download(model) {} }
            assertFalse(store.isInstalled(model))
            assertEquals(emptyList<String>(), files())
        }
    }

    @Test
    fun `a file that arrived whole is not asked for again`() {
        val server = Server()
        val store = store(server)
        store.folder(model).mkdirs()
        File(store.folder(model), "encoder.onnx.part").writeBytes(encoder)
        store.download(model) {}
        assertTrue(store.isInstalled(model))
        assertEquals(listOf("tokens.txt" to 0L), server.asked)
    }

    @Test
    fun `only HTTPS is used`() {
        assertThrows(IOException::class.java) { HttpsFetcher.open("http://huggingface.co/x", 0) }
        assertThrows(IOException::class.java) { HttpsFetcher.open("file:/etc/hostname", 0) }
    }

    @Test
    fun `every model in the app is pinned`() {
        assertEquals(SPEECH_MODELS.size, SPEECH_MODELS.map(SpeechModel::id).toSet().size)
        for (model in SPEECH_MODELS) {
            assertTrue(model.id, model.revision.matches(Regex("[0-9a-f]{40}")))
            assertEquals(model.id, model.files.size, model.files.map(ModelFile::name).toSet().size)
            for (file in model.files) {
                assertTrue(file.name, file.sha256.matches(Regex("[0-9a-f]{64}")))
                assertTrue(model.url(file), model.url(file).startsWith("https://huggingface.co/"))
            }
            val needed = when (model.kind) {
                SpeechModel.Kind.WHISPER -> listOf(Role.ENCODER, Role.DECODER, Role.TOKENS)
                else -> listOf(Role.ENCODER, Role.DECODER, Role.JOINER, Role.TOKENS)
            }
            needed.forEach(model::file)
        }
    }
}
