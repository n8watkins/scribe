package dev.n8builds.scribe

import android.Manifest
import android.app.Notification
import android.app.Service
import android.appwidget.AppWidgetManager
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Looper
import android.view.View
import android.widget.TextView
import dev.n8builds.scribe.audio.Recording
import dev.n8builds.scribe.audio.SAMPLE_RATE
import dev.n8builds.scribe.audio.WavWriter
import dev.n8builds.scribe.audio.readWav
import dev.n8builds.scribe.notes.Entry
import dev.n8builds.scribe.notes.Kind
import dev.n8builds.scribe.notes.NoteState
import dev.n8builds.scribe.notes.NoteStore
import dev.n8builds.scribe.notes.newEntryId
import dev.n8builds.scribe.widget.RecordWidget
import java.io.File
import kotlinx.coroutines.runBlocking
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.android.controller.ServiceController
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowAudioRecord

/** The service and the widget with Android's own classes and a made-up microphone, on the owner's Android and a newer one. */
@RunWith(RobolectricTestRunner::class)
@Config(application = ScribeApp::class, sdk = [33, 35])
class ScribeServiceTest {
    private val app = RuntimeEnvironment.getApplication() as ScribeApp
    private lateinit var service: ServiceController<ScribeService>

    /** What the microphone hears. */
    @Volatile
    private var loudness: Short = 5000

    @Before
    fun start() {
        shadowOf(app).grantPermissions(Manifest.permission.RECORD_AUDIO)
        ShadowAudioRecord.setSourceProvider {
            object : ShadowAudioRecord.AudioRecordSource {
                override fun readInShortArray(audioData: ShortArray, offset: Int, size: Int, isBlocking: Boolean): Int {
                    // Nothing is left over when the recording stops.
                    if (!isBlocking) return 0
                    // Much faster than real time, but not as fast as the disk can take it.
                    Thread.sleep(2)
                    audioData.fill(loudness, offset, offset + size)
                    return size
                }
            }
        }
        service = Robolectric.buildService(ScribeService::class.java).create()
    }

    /** It always ends by itself, and only then is nothing using the database any more. */
    @After
    fun stop() {
        send(ScribeService.STOP, 99)
        waitUntil("the end of the service") { shadow.isStoppedBySelf }
        runBlocking { app.mended.join() }
        app.notes.close()
    }

    private fun send(action: String, id: Int = 1) {
        service.get().onStartCommand(Intent(action), 0, id)
    }

    private fun waitUntil(what: String, condition: () -> Boolean) {
        val end = System.nanoTime() + 20_000_000_000
        while (!condition()) {
            check(System.nanoTime() < end) { "Never came: $what" }
            shadowOf(Looper.getMainLooper()).idle()
            Thread.sleep(5)
        }
    }

    private val shadow get() = shadowOf(service.get() as Service)
    private val running get() = app.recording.value as? Recording.Running

    private fun note(): Entry = app.notes.get(app.notes.list(null).single().id)!!

    private fun recordSeconds(seconds: Int) {
        send(ScribeService.RECORD)
        waitUntil("$seconds seconds") { (running?.seconds ?: 0) >= seconds }
    }

    private fun stopRecording() {
        send(ScribeService.STOP, 2)
        waitUntil("the end of the recording") { app.recording.value is Recording.Stopped }
    }

    @Test
    fun `one tap records and the next one saves`() {
        recordSeconds(2)
        assertEquals(ServiceInfo.FOREGROUND_SERVICE_TYPE_MICROPHONE, service.get().foregroundServiceType)
        val shown = shadow.lastForegroundNotification
        assertTrue(shown.extras.getBoolean(Notification.EXTRA_SHOW_CHRONOMETER))
        assertEquals(listOf("Stop and save", "Make it a note"), shown.actions.map { it.title })
        assertEquals(Notification.VISIBILITY_PUBLIC, shown.visibility)

        stopRecording()
        assertEquals(Recording.Stopped(null), app.recording.value)
        val note = note()
        assertEquals(NoteState.WAITING, note.state)
        assertTrue(note.seconds!! >= 2)
        val sound = note.sound!!.inputStream().use(::readWav)
        assertEquals(note.seconds, sound.size / SAMPLE_RATE.toDouble(), 0.001)
        assertTrue(sound.all { it > 0.1f })

        // Without a model there is nothing more to do, so it goes away.
        waitUntil("the end of the service") { shadow.isStoppedBySelf }
        assertTrue(shadow.isForegroundStopped)
    }

    @Test
    fun `it is a transcription unless somebody says while it records that it is a note`() {
        recordSeconds(1)
        assertFalse(running!!.isNote)
        val id = running!!.noteId!!
        send(ScribeService.MAKE_NOTE, 2)
        assertTrue(running!!.isNote)
        assertEquals(listOf("Stop and save", "Not a note"), shadow.lastForegroundNotification.actions.map { it.title })
        // Not only at the end: the phone may end the app before that.
        waitUntil("the note in the database") { app.notes.get(id)!!.kind == Kind.NOTE }
        val then = running!!.seconds
        waitUntil("another second") { running!!.seconds > then }
        assertTrue(running!!.isNote)
        stopRecording()
        assertEquals(Kind.NOTE, note().kind)

        // The next one starts as a transcription again.
        recordSeconds(1)
        assertFalse(running!!.isNote)
        val next = running!!.noteId!!
        send(ScribeService.MAKE_NOTE, 4)
        send(ScribeService.MAKE_TRANSCRIPTION, 5)
        stopRecording()
        assertEquals(Kind.DICTATION, app.notes.get(next)!!.kind)
    }

    @Test
    fun `a press that comes after the recording changes nothing`() {
        recordSeconds(1)
        stopRecording()
        send(ScribeService.MAKE_NOTE, 3)
        assertEquals(Kind.DICTATION, note().kind)
    }

    @Test
    fun `the sound is on the disk while it is recorded`() {
        recordSeconds(3)
        val file = File(app.filesDir, "notes/${running!!.noteId}.wav")
        assertTrue(file.inputStream().use(::readWav).size >= 2 * SAMPLE_RATE)
        stopRecording()
    }

    @Test
    fun `a second start changes nothing`() {
        recordSeconds(1)
        val id = running!!.noteId
        send(ScribeService.RECORD, 2)
        assertEquals(id, running!!.noteId)
        stopRecording()
        assertEquals(id, note().id)
    }

    @Test
    fun `without the permission it says so and does not record`() {
        shadowOf(app).denyPermissions(Manifest.permission.RECORD_AUDIO)
        send(ScribeService.RECORD)
        assertNotNull((app.recording.value as Recording.Stopped).problem)
        // Android would end the app if it had not gone to the foreground at all.
        assertEquals(1, shadow.lastForegroundNotificationId)
        assertTrue(shadow.isStoppedBySelf)
    }

    @Test
    fun `a silent recording is kept and says what may be wrong`() {
        loudness = 0
        recordSeconds(1)
        stopRecording()
        val note = note()
        assertEquals(NoteState.EMPTY, note.state)
        assertTrue("silent" in note.remark!!)
        assertNotNull(note.sound)
    }

    @Test
    fun `a clip for the speed test is no note`() {
        send(ScribeService.RECORD_CLIP)
        waitUntil("a second") { (running?.seconds ?: 0) >= 1 }
        assertNull(running!!.noteId)
        stopRecording()
        assertEquals(0, app.notes.list(null).size)
        assertEquals(1, app.clips.all().count { !it.bundled })
    }

    @Test
    fun `a stop after Android ended the app keeps what was said`() {
        // This process looks for what the last one left as soon as it starts, and must not find it half written.
        runBlocking { app.mended.join() }
        // As the last process left it: the sound is there, and nobody said that it is over.
        val cutOff = newEntryId()
        val last = NoteStore(app, File(app.filesDir, "notes"))
        WavWriter(last.startRecording(cutOff)).write(ShortArray(SAMPLE_RATE * 2) { 900 }, SAMPLE_RATE * 2)
        last.close()
        app.notes.mend()
        send(ScribeService.STOP)
        waitUntil("the end of the service") { shadow.isStoppedBySelf }
        assertEquals(Recording.Idle, app.recording.value)
        assertEquals(cutOff, note().id)
        assertEquals(NoteState.WAITING, note().state)
        assertEquals(2.0, note().seconds!!, 0.001)
    }

    @Test
    fun `ended by Android and started again, it writes and does not record`() {
        service.get().onStartCommand(null, 0, 1)
        waitUntil("the end of the service") { shadow.isStoppedBySelf }
        assertEquals(Recording.Idle, app.recording.value)
    }

    @Test
    fun `the widget shows what is going on`() {
        val widgets = AppWidgetManager.getInstance(app)
        val id = shadowOf(widgets).createWidget(RecordWidget::class.java, R.layout.widget_large)
        fun <T : View> part(part: Int): T = shadowOf(widgets).getViewFor(id).findViewById(part)

        RecordWidget.refresh(app)
        assertEquals("Record", part<TextView>(R.id.widget_label).text)
        assertEquals(View.GONE, part<View>(R.id.widget_time).visibility)

        recordSeconds(1)
        assertEquals("Stop", part<TextView>(R.id.widget_label).text)
        assertEquals(View.VISIBLE, part<View>(R.id.widget_time).visibility)

        stopRecording()
        assertEquals("Record", part<TextView>(R.id.widget_label).text)

        shadowOf(app).denyPermissions(Manifest.permission.RECORD_AUDIO)
        RecordWidget.refresh(app)
        assertEquals("Set up", part<TextView>(R.id.widget_label).text)
        assertEquals("Allow the microphone", part<View>(R.id.widget_button).contentDescription)
    }

    @Test
    fun `the widget's two buttons are two different ones`() {
        assertFalse(ScribeService.recordIntent(app) == ScribeService.stopIntent(app))
        for ((intent, action) in listOf(ScribeService.recordIntent(app) to ScribeService.RECORD, ScribeService.stopIntent(app) to ScribeService.STOP)) {
            assertTrue(shadowOf(intent).isForegroundService)
            assertTrue(shadowOf(intent).isImmutable)
            assertEquals(action, shadowOf(intent).savedIntent.action)
        }
    }

    @Test
    fun `an unknown model downloads nothing`() {
        service.get().onStartCommand(Intent(ScribeService.DOWNLOAD).putExtra(ScribeService.MODEL, "none"), 0, 1)
        assertEquals(1, shadow.lastForegroundNotificationId)
        assertTrue(shadow.isStoppedBySelf)
    }
}
