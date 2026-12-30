package dev.n8builds.scribe.speedtest

import java.io.File

/** What Linux says about this process in `/proc/self/status`. Memory in MB, 0 when the line is missing. */
data class ProcessStatus(val peakMb: Int, val ownMb: Int, val cores: String) {
    companion object {
        fun read(): ProcessStatus = parse(File("/proc/self/status").readText())

        fun parse(status: String): ProcessStatus {
            val lines = status.lineSequence().associate { it.substringBefore(':') to it.substringAfter(':').trim() }
            val mb = { name: String -> ((lines[name]?.substringBefore(' ')?.toLongOrNull() ?: 0) / 1024).toInt() }
            return ProcessStatus(peakMb = mb("VmHWM"), ownMb = mb("RssAnon"), cores = lines["Cpus_allowed_list"].orEmpty())
        }
    }
}
