package org.tapkvm.android

import android.Manifest
import android.content.ContentUris
import android.content.pm.PackageManager
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Color
import android.media.MediaExtractor
import android.media.MediaFormat
import android.net.Uri
import android.provider.MediaStore
import android.view.Surface
import androidx.compose.ui.test.junit4.v2.createComposeRule
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import java.io.File
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

/** Snapshots and recordings in the gallery of a real Android (D227), without a permission for media. */
@RunWith(AndroidJUnit4::class)
class GalleryTest {
    @get:Rule
    val rule = createComposeRule()

    private val context = InstrumentationRegistry.getInstrumentation().targetContext
    private val gallery = Gallery(context)
    private val made = mutableListOf<Uri>()

    @Before
    fun noPermissionForMedia() {
        listOf(Manifest.permission.READ_MEDIA_VIDEO, Manifest.permission.READ_MEDIA_IMAGES, Manifest.permission.WRITE_EXTERNAL_STORAGE).forEach {
            assertEquals(it, PackageManager.PERMISSION_DENIED, context.checkSelfPermission(it))
        }
    }

    @After
    fun removeWhatTheTestMade() = made.forEach { context.contentResolver.delete(it, null, null) }

    private fun about(uri: Uri, column: String): String =
        context.contentResolver.query(uri, arrayOf(column), null, null, null)!!.use { c ->
            assertTrue("$uri is in the gallery", c.moveToFirst())
            c.getString(0)
        }

    @Test
    fun aRecordingIsAVideoWithSoundThatAndroidReads() {
        val file = File(context.cacheDir, "tapkvm-gallery-test.mkv")
        InstrumentationRegistry.getInstrumentation().context.assets.open("recording.mkv").use { from -> file.outputStream().use { from.copyTo(it) } }
        val size = file.length()
        val uri = gallery.keepVideo(file).also { made += it }
        assertFalse("the copy of the app is gone", file.exists())
        assertEquals("tapkvm-gallery-test.mkv", about(uri, MediaStore.MediaColumns.DISPLAY_NAME))
        assertEquals("Movies/TapKVM/", about(uri, MediaStore.MediaColumns.RELATIVE_PATH))
        assertEquals("video/x-matroska", about(uri, MediaStore.MediaColumns.MIME_TYPE))
        assertEquals("0", about(uri, MediaStore.MediaColumns.IS_PENDING))
        assertEquals(size.toString(), about(uri, MediaStore.MediaColumns.SIZE))
        val x = MediaExtractor()
        context.contentResolver.openFileDescriptor(uri, "r")!!.use { x.setDataSource(it.fileDescriptor) }
        val tracks = (0 until x.trackCount).map { x.getTrackFormat(it).getString(MediaFormat.KEY_MIME) }
        assertEquals(listOf("video/avc", "audio/opus"), tracks)
        tracks.indices.forEach(x::selectTrack)
        val seen = IntArray(2)
        do { seen[x.sampleTrackIndex]++ } while (x.advance())
        x.release()
        assertEquals("each picture and each packet of sound", listOf(30, 30), seen.toList())
    }

    @Test
    fun aRecordingThatDoesNotGoToTheGalleryStaysInTheApp() {
        val dir = File(context.cacheDir, "tapkvm-gallery-dir.mkv").also { it.mkdirs() } // cannot be read as a file
        assertTrue(runCatching { gallery.keepVideo(dir) }.isFailure)
        assertTrue(dir.exists())
        val left = context.contentResolver.query(
            MediaStore.Video.Media.EXTERNAL_CONTENT_URI, arrayOf(MediaStore.MediaColumns._ID), "${MediaStore.MediaColumns.DISPLAY_NAME} LIKE 'tapkvm-gallery-dir%'", null, null,
        )!!.use { c -> generateSequence { if (c.moveToNext()) ContentUris.withAppendedId(MediaStore.Video.Media.EXTERNAL_CONTENT_URI, c.getLong(0)) else null }.toList() }
        dir.delete()
        assertEquals("no half file in the gallery", emptyList<Uri>(), left)
    }

    /** What is on the surface of the viewer becomes a PNG in the size of the stream. */
    @Test
    fun aSnapshotShowsWhatTheViewerShows() {
        val e = FakeEngine().apply { boxes = """[{"name":"rack","address":"192.0.2.5:443","signedIn":true,"tunnel":false,"status":"online"}]""" }
        val m = AppModel(e, AtOnce, MapPrefs())
        m.poll()
        m.open(m.boxes.single())
        m.poll()
        var shown: Surface? = null
        rule.setContent { TapKvmTheme(m.theme) { ViewerScreen(m, m.screen as Screen.Viewer, { shown = it }) {} } }
        rule.waitUntil(10_000) { shown?.isValid == true }
        rule.runOnIdle {
            // The engine draws in the size of the stream, whatever the size of the view.
            val c = shown!!.lockCanvas(null)
            c.drawColor(Color.rgb(200, 30, 60))
            shown!!.unlockCanvasAndPost(c)
        }
        var got: Bitmap? = null
        repeat(20) {
            if (got?.getPixel(640, 360).let { p -> p != null && Color.red(p) > 150 }) return@repeat
            val done = CountDownLatch(1)
            rule.runOnUiThread { copyOf(shown, 1280, 720) { b -> got = b; done.countDown() } }
            assertTrue(done.await(10, TimeUnit.SECONDS))
            Thread.sleep(50)
        }
        assertNotNull(got)
        val uri = gallery.keepPicture(got!!, "tapkvm-gallery-shot").also { made += it }
        assertEquals("Pictures/TapKVM/", about(uri, MediaStore.MediaColumns.RELATIVE_PATH))
        assertEquals("tapkvm-gallery-shot.png", about(uri, MediaStore.MediaColumns.DISPLAY_NAME))
        val png = context.contentResolver.openInputStream(uri)!!.use(BitmapFactory::decodeStream)
        assertEquals(1280 to 720, png.width to png.height)
        val p = png.getPixel(640, 360)
        assertTrue("$p", Color.red(p) in 185..215 && Color.green(p) in 15..45 && Color.blue(p) in 45..75)
    }

    @Test
    fun withoutASurfaceThereIsNoSnapshot() {
        var asked = 0
        copyOf(null, 1280, 720) { assertEquals(null, it); asked++ }
        assertEquals(1, asked)
    }
}
