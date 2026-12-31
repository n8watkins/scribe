package dev.n8builds.scribe.speedtest

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import dev.n8builds.scribe.transcribe.exitReason
import org.junit.Test

private val PHONE = Phone("samsung SM-G781B", "QTI SM8250", "13", 5432, ownRecognizer = true)

internal fun done(text: String) =
    Outcome.Done(Measurement(2.04, 1.5, 1.25, peakMb = 1100, peakOwnMb = 420, cores = "0-7", text = text))

internal fun result(outcome: Outcome, bundled: Boolean = true) = RunResult(
    modelName = "Parakeet v3",
    clipName = if (bundled) "Speech, 11 seconds" else "My recording 1",
    clipSeconds = 11.0,
    clipBundled = bundled,
    before = Heat(0, 30.1),
    hottestStatus = 2,
    after = Heat(1, 31.5),
    outcome = outcome,
)

class ReportTest {
    private fun report(vararg results: RunResult) =
        report(PHONE, "Scribe 0.1.0", "sherpa-onnx 2.0.4", threads = 4, results = results.toList())

    @Test
    fun `it has every number`() {
        assertEquals(
            """
            Scribe speed test
            Phone: samsung SM-G781B, QTI SM8250, Android 13, 5432 MB memory
            App: Scribe 0.1.0, sherpa-onnx 2.0.4, 4 threads
            Android's own offline recognizer: yes

            Parakeet v3 | Speech, 11 seconds (11.0 s)
            Cold: 3.5 s (load 2.0 s + text 1.5 s)
            Warm: 1.3 s (8.8 times as fast as speech)
            Peak memory: 1100 MB, 420 MB of which the phone cannot free
            Cores: 0-7
            Heat: hot (moderate) at most, battery 30.1 to 31.5 C
            Text: And so
            """.trimIndent(),
            report(result(done("And so"))),
        )
    }

    @Test
    fun `nothing the owner said or named is in it`() {
        val text = report(result(done("my secret plan"), bundled = false))
        assertFalse(text, "secret" in text)
        assertFalse(text, "Text:" in text)
        assertTrue(text, "Own recording (11.0 s)" in text)
        assertTrue(text, "Warm: 1.3 s" in text)
    }

    @Test
    fun `a failure is in it as a failure`() {
        val text = report(result(Outcome.Failed(exitReason(null))))
        assertTrue(text, "FAILED: It ended without an answer" in text)
        assertTrue(text, "Heat: hot (moderate) at most" in text)
    }

    @Test
    fun `memory and cores are read from what Linux says`() {
        val status = "Name:\tscribe:engine\nVmHWM:\t 1048576 kB\nVmRSS:\t  900000 kB\nRssAnon:\t  512000 kB\n" +
            "Cpus_allowed:\tff\nCpus_allowed_list:\t0-7\n"
        assertEquals(ProcessStatus(peakMb = 1024, ownMb = 500, cores = "0-7"), ProcessStatus.parse(status))
        assertEquals(ProcessStatus(0, 0, ""), ProcessStatus.parse(""))
    }
}
