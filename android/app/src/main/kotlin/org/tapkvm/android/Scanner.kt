package org.tapkvm.android

import android.Manifest
import android.content.Context
import android.content.pm.PackageManager
import android.graphics.ImageDecoder
import android.graphics.ImageFormat
import android.graphics.SurfaceTexture
import android.hardware.camera2.CameraCaptureSession
import android.hardware.camera2.CameraCharacteristics
import android.hardware.camera2.CameraDevice
import android.hardware.camera2.CameraManager
import android.hardware.camera2.CaptureRequest
import android.hardware.camera2.params.OutputConfiguration
import android.hardware.camera2.params.SessionConfiguration
import android.media.ImageReader
import android.net.Uri
import android.os.Handler
import android.os.HandlerThread
import android.os.Looper
import android.util.Log
import android.util.Size
import android.view.Surface
import android.view.TextureView
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import kotlin.concurrent.thread

/** The pairing-code scanner: the camera, or a picture of the code. */
@Composable
fun ScannerSheet(m: AppModel) {
    val ctx = LocalContext.current
    var problem by remember { mutableStateOf<String?>(null) }
    var allowed by remember { mutableStateOf(ctx.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { ok ->
        allowed = ok
        if (!ok) problem = "Camera access is off for TapKVM. Allow it in Android's settings (Apps, TapKVM, Permissions), or choose a picture of the code."
    }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        if (uri != null) readPicture(ctx, uri) { code -> if (code != null) m.code(code) else problem = "No pairing code in that picture." }
    }
    LaunchedEffect(Unit) { if (!allowed) ask.launch(Manifest.permission.CAMERA) }
    Title("Scan the pairing code")
    Small("The box's admin page shows it under Clients, Add a client.")
    Surface(color = Color.Black, shape = MaterialTheme.shapes.large, modifier = Modifier.fillMaxWidth().aspectRatio(4f / 3f).clip(MaterialTheme.shapes.large)) {
        Box(contentAlignment = Alignment.Center) {
            if (allowed) {
                CameraView(onCode = { m.code(it) }, onProblem = { problem = it })
            }
            problem?.let { Text(it, color = OnPicture, modifier = Modifier.padding(16.dp)) }
        }
    }
    if (allowed && problem == null) Small("Point the camera at the code.")
    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        FilledTonalButton(onClick = { pick.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly)) }) { Text("Choose a picture") }
        OutlinedButton(onClick = m::closeSheet) { Text("Cancel") }
    }
}

/** The camera's preview, with each new frame read for a code (on the camera's own thread). */
@Composable
private fun CameraView(onCode: (String) -> Unit, onProblem: (String) -> Unit) {
    val ctx = LocalContext.current
    val main = remember { Handler(Looper.getMainLooper()) }
    val cam = remember { CameraScan(ctx, { c -> main.post { onCode(c) } }, { p -> main.post { onProblem(p) } }) }
    DisposableEffect(Unit) { onDispose { cam.stop() } }
    AndroidView(
        factory = { c ->
            TextureView(c).apply {
                surfaceTextureListener = object : TextureView.SurfaceTextureListener {
                    override fun onSurfaceTextureAvailable(t: SurfaceTexture, w: Int, h: Int) = cam.start(t)
                    override fun onSurfaceTextureSizeChanged(t: SurfaceTexture, w: Int, h: Int) {}
                    override fun onSurfaceTextureDestroyed(t: SurfaceTexture): Boolean {
                        cam.stop()
                        return true
                    }
                    override fun onSurfaceTextureUpdated(t: SurfaceTexture) {}
                }
            }
        },
        modifier = Modifier.fillMaxSize(),
    )
}

/** Camera2 on its own thread: the back camera to a preview and to an ImageReader for codes. */
private class CameraScan(private val ctx: Context, private val found: (String) -> Unit, private val problem: (String) -> Unit) {
    private val thread = HandlerThread("tapkvm-camera").also { it.start() }
    private val handler = Handler(thread.looper)
    private var camera: CameraDevice? = null
    private var session: CameraCaptureSession? = null
    private var reader: ImageReader? = null
    private var preview: Surface? = null
    private var luma = ByteArray(0)
    private var angle = 0
    private var done = false

    fun start(texture: SurfaceTexture) {
        handler.post { open(texture) }
    }

    fun stop() {
        handler.post {
            session?.close()
            camera?.close()
            reader?.close()
            preview?.release()
            session = null
            camera = null
            reader = null
            preview = null
        }
        thread.quitSafely()
    }

    private fun open(texture: SurfaceTexture) {
        try {
            val manager = ctx.getSystemService(CameraManager::class.java)
            val ids = manager.cameraIdList
            val id = ids.firstOrNull { manager.getCameraCharacteristics(it).get(CameraCharacteristics.LENS_FACING) == CameraCharacteristics.LENS_FACING_BACK }
                ?: ids.firstOrNull() ?: return problem("This device has no camera.")
            val about = manager.getCameraCharacteristics(id)
            angle = about.get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 0
            val sizes = about.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP)?.getOutputSizes(ImageFormat.YUV_420_888) ?: emptyArray()
            val size = nearest(sizes)
            texture.setDefaultBufferSize(size.width, size.height)
            preview = Surface(texture)
            reader = ImageReader.newInstance(size.width, size.height, ImageFormat.YUV_420_888, 2).also { it.setOnImageAvailableListener(::frame, handler) }
            manager.openCamera(id, object : CameraDevice.StateCallback() {
                override fun onOpened(d: CameraDevice) {
                    camera = d
                    configure(d)
                }
                override fun onDisconnected(d: CameraDevice) {
                    d.close()
                    camera = null
                }
                override fun onError(d: CameraDevice, error: Int) {
                    d.close()
                    camera = null
                    problem(if (error == ERROR_CAMERA_IN_USE || error == ERROR_MAX_CAMERAS_IN_USE) "Another app uses the camera." else "The camera could not start (error $error).")
                }
            }, handler)
        } catch (e: SecurityException) {
            problem("Camera access is off for TapKVM.")
        } catch (e: Exception) {
            Log.w("TapKVM", "camera: $e")
            problem("The camera could not start.")
        }
    }

    private fun configure(d: CameraDevice) {
        val r = reader ?: return
        val p = preview ?: return
        val outs = listOf(OutputConfiguration(p), OutputConfiguration(r.surface))
        d.createCaptureSession(SessionConfiguration(SessionConfiguration.SESSION_REGULAR, outs, { handler.post(it) }, object : CameraCaptureSession.StateCallback() {
            override fun onConfigured(s: CameraCaptureSession) {
                session = s
                val b = d.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW)
                b.addTarget(p)
                b.addTarget(r.surface)
                b.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE)
                s.setRepeatingRequest(b.build(), null, handler)
            }
            override fun onConfigureFailed(s: CameraCaptureSession) = problem("The camera could not be set up.")
        }))
    }

    private fun frame(r: ImageReader) {
        val img = r.acquireLatestImage() ?: return
        img.use {
            if (done) return
            val y = it.planes[0]
            val buf = y.buffer
            if (luma.size != buf.remaining()) luma = ByteArray(buf.remaining())
            buf.get(luma)
            val code = Engine.scanFrame(luma, it.width, it.height, y.rowStride, angle)
            if (code != null) {
                done = true
                found(code)
            }
        }
    }

    /** The output size nearest 1280×720: sharp enough for a code on a screen, quick to read. */
    private fun nearest(sizes: Array<Size>): Size =
        sizes.filter { it.width <= 1920 }.minByOrNull { kotlin.math.abs(it.width.toLong() * it.height - 1280L * 720L) } ?: Size(1280, 720)
}

/** Decode a picture (at most 2048 pixels on its longer side) off the main thread and read its code. */
fun readPicture(ctx: Context, uri: Uri, done: (String?) -> Unit) {
    val main = Handler(Looper.getMainLooper())
    thread(name = "tapkvm-picture") {
        val code = try {
            val bitmap = ImageDecoder.decodeBitmap(ImageDecoder.createSource(ctx.contentResolver, uri)) { d, info, _ ->
                val (w, h) = info.size.width to info.size.height
                val longer = maxOf(w, h)
                if (longer > 2048) d.setTargetSize(maxOf(1, w * 2048 / longer), maxOf(1, h * 2048 / longer))
                d.allocator = ImageDecoder.ALLOCATOR_SOFTWARE
            }
            val px = IntArray(bitmap.width * bitmap.height)
            bitmap.getPixels(px, 0, bitmap.width, 0, 0, bitmap.width, bitmap.height)
            Engine.scanPicture(px, bitmap.width, bitmap.height).also { bitmap.recycle() }
        } catch (e: Exception) {
            Log.w("TapKVM", "picture not read: $e")
            null
        }
        main.post { done(code) }
    }
}
