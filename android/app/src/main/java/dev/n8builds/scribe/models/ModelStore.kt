package dev.n8builds.scribe.models

import android.annotation.SuppressLint
import java.io.File
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import javax.net.ssl.HttpsURLConnection

/** An answer to a download request: the bytes from [startsAt] on. */
class Fetched(val startsAt: Long, val body: InputStream)

fun interface Fetcher {
    /** Asks for [url] from byte [from] on. The server may start at 0 instead. */
    fun open(url: String, from: Long): Fetched
}

/** The only thing in the app that uses the network. HTTPS only; a redirect to anything else is not followed. */
object HttpsFetcher : Fetcher {
    override fun open(url: String, from: Long): Fetched {
        val connection = URL(url).openConnection() as? HttpsURLConnection
            ?: throw IOException("Downloads use HTTPS only")
        connection.connectTimeout = 20_000
        connection.readTimeout = 30_000
        connection.setRequestProperty("User-Agent", "scribe-android")
        // The sizes and checksums are of the plain file.
        connection.setRequestProperty("Accept-Encoding", "identity")
        if (from > 0) connection.setRequestProperty("Range", "bytes=$from-")
        return when (val code = connection.responseCode) {
            HttpURLConnection.HTTP_OK -> Fetched(0, connection.inputStream)
            HttpURLConnection.HTTP_PARTIAL -> Fetched(from, connection.inputStream)
            else -> {
                connection.disconnect()
                throw IOException("The server answered $code")
            }
        }
    }
}

/**
 * The downloaded models, one folder each under [root].
 *
 * A file gets its real name only after its size and SHA-256 were right, so a file that is there under that name
 * is whole. Until then it is `<name>.part`, which a stopped download carries on from.
 */
class ModelStore(private val root: File, private val fetcher: Fetcher = HttpsFetcher) {

    /** The revision is in the name, so a model that moves to a newer one is downloaded afresh. */
    fun folder(model: SpeechModel): File = File(root, "${model.id}-${model.revision.take(8)}")

    fun isInstalled(model: SpeechModel): Boolean = model.files.all { has(model, it) }

    private fun has(model: SpeechModel, file: ModelFile) = File(folder(model), file.name).length() == file.bytes

    fun delete(model: SpeechModel) {
        folder(model).deleteRecursively()
    }

    /**
     * Downloads what is missing of [model]. Blocks. [progress] gets the bytes of the model that are here, many
     * times a second, and stops the download by throwing; what has arrived is kept for the next try.
     */
    @SuppressLint("UsableSpace") // Does not count what Android could clear from other apps' caches: careful is fine.
    fun download(model: SpeechModel, progress: (Long) -> Unit) {
        val folder = folder(model)
        if (!folder.isDirectory && !folder.mkdirs()) throw IOException("Cannot make a folder for the model")
        val missing = model.files.filterNot { has(model, it) }
        val needed = missing.sumOf { it.bytes - part(folder, it).length() }
        if (folder.usableSpace < needed + SPARE_BYTES) {
            throw IOException("Not enough free space: ${needed / 1_000_000} MB needed")
        }
        var done = model.bytes - missing.sumOf(ModelFile::bytes)
        progress(done)
        for (file in missing) {
            fetch(model.url(file), file, folder) { progress(done + it) }
            done += file.bytes
        }
    }

    private fun part(folder: File, file: ModelFile) = File(folder, file.name + ".part")

    private fun fetch(url: String, file: ModelFile, folder: File, progress: (Long) -> Unit) {
        val part = part(folder, file)
        if (part.length() > file.bytes) part.delete()
        val sha = MessageDigest.getInstance("SHA-256")
        var length = part.length()
        if (length < file.bytes) {
            val fetched = fetcher.open(url, length)
            fetched.body.use { body ->
                if (fetched.startsAt != length) length = 0
                FileOutputStream(part, length > 0).use { out ->
                    val buffer = ByteArray(BUFFER_BYTES)
                    while (true) {
                        val read = body.read(buffer)
                        if (read < 0) break
                        length += read
                        if (length > file.bytes) break
                        out.write(buffer, 0, read)
                        progress(length)
                    }
                }
            }
        }
        if (length < file.bytes) throw IOException("The download of ${file.name} stopped early")
        if (length == file.bytes) part.inputStream().use { input ->
            val buffer = ByteArray(BUFFER_BYTES)
            while (true) {
                val read = input.read(buffer)
                if (read < 0) break
                sha.update(buffer, 0, read)
                progress(length)
            }
        }
        if (length != file.bytes || sha.digest().toHex() != file.sha256) {
            part.delete()
            throw IOException("${file.name} is not the expected file, so it was deleted")
        }
        if (!part.renameTo(File(folder, file.name))) throw IOException("Cannot save ${file.name}")
    }

    private fun ByteArray.toHex() = joinToString("") { "%02x".format(it) }

    private companion object {
        const val BUFFER_BYTES = 1 shl 16

        /** Left free on the phone after a download. */
        const val SPARE_BYTES = 200_000_000L
    }
}
