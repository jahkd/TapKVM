package org.tapkvm.android

import android.content.ContentValues
import android.content.Context
import android.graphics.Bitmap
import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import android.view.PixelCopy
import android.view.Surface
import java.io.File
import java.io.IOException
import java.io.OutputStream
import java.time.LocalDateTime
import java.time.format.DateTimeFormatter
import java.util.Locale

/** Where other apps find the pictures and recordings of the viewer. */
const val PICTURES = "Pictures/TapKVM"
const val MOVIES = "Movies/TapKVM"

/** `tapkvm-2026-12-31_00-09-34-446`, the time of this phone: as the desktop client names its files. */
fun captureName(at: LocalDateTime): String = "tapkvm-" + at.format(DateTimeFormatter.ofPattern("yyyy-MM-dd_HH-mm-ss-SSS", Locale.ROOT))

/**
 * The pictures and recordings of the viewer, in the gallery of the phone (D227). An app can add its
 * own files there without a permission, on each Android from 10. It cannot read those of other apps.
 */
class Gallery(private val context: Context) {
    /** Copy a complete recording to the gallery, then delete it here. Throws when that does not work. */
    fun keepVideo(file: File): Uri = synchronized(copying) {
        val uri = add(MediaStore.Video.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY), file.name, "video/x-matroska", MOVIES) { out ->
            file.inputStream().use { it.copyTo(out, 1 shl 20) }
        }
        file.delete()
        uri
    }

    fun keepPicture(picture: Bitmap, name: String): Uri =
        add(MediaStore.Images.Media.getContentUri(MediaStore.VOLUME_EXTERNAL_PRIMARY), "$name.png", "image/png", PICTURES) { out ->
            if (!picture.compress(Bitmap.CompressFormat.PNG, 100, out)) throw IOException("The picture is not saved.")
        }

    /** Other apps see the file when it is complete. A file that is not complete does not stay. */
    private fun add(to: Uri, name: String, type: String, folder: String, write: (OutputStream) -> Unit): Uri {
        val r = context.contentResolver
        val about = ContentValues().apply {
            put(MediaStore.MediaColumns.DISPLAY_NAME, name)
            put(MediaStore.MediaColumns.MIME_TYPE, type)
            put(MediaStore.MediaColumns.RELATIVE_PATH, folder)
            put(MediaStore.MediaColumns.IS_PENDING, 1)
        }
        val uri = r.insert(to, about) ?: throw IOException("Android made no file.")
        try {
            (r.openOutputStream(uri) ?: throw IOException("Android opened no file.")).use(write)
            r.update(uri, ContentValues().apply { put(MediaStore.MediaColumns.IS_PENDING, 0) }, null, null)
        } catch (e: Exception) {
            r.delete(uri, null, null)
            throw e
        }
        return uri
    }

    private companion object {
        /** One at a time: the start of the app can find a file that is still copied. */
        val copying = Any()
    }
}

/** What the surface shows now, `width` × `height`, or null when Android cannot copy it. Software and hardware decoding are the same here. */
fun copyOf(surface: Surface?, width: Int, height: Int, done: (Bitmap?) -> Unit) {
    if (surface == null || !surface.isValid || width <= 0 || height <= 0) return done(null)
    val picture = Bitmap.createBitmap(width, height, Bitmap.Config.ARGB_8888)
    try {
        PixelCopy.request(surface, picture, { r -> done(picture.takeIf { r == PixelCopy.SUCCESS }) }, Handler(Looper.getMainLooper()))
    } catch (_: IllegalArgumentException) {
        done(null) // the surface ended in this moment
    }
}
