package org.tapkvm.android

import android.Manifest
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.ImageDecoder
import android.graphics.ImageFormat
import android.graphics.Matrix
import android.graphics.SurfaceTexture
import android.hardware.camera2.CameraCaptureSession
import android.hardware.display.DisplayManager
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
import android.provider.Settings
import android.util.Log
import android.view.Surface
import android.view.TextureView
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.key
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

/** The pairing-code scanner: the camera, or a picture of the code. */
@OptIn(ExperimentalLayoutApi::class)
@Composable
fun ScannerSheet(m: AppModel) {
    val ctx = LocalContext.current
    var problem by remember { mutableStateOf<String?>(null) }
    // What the last chosen picture gave: apart from the camera, which has its own problems.
    var picture by remember { mutableStateOf<String?>(null) }
    var refused by remember { mutableStateOf(false) }
    fun granted() = ctx.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED
    var allowed by remember { mutableStateOf(granted()) }
    val ask = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) {
        // Android's own state counts: a question that was cut short answers no, also when the camera is allowed.
        allowed = granted()
        refused = !allowed
    }
    val pick = rememberLauncherForActivityResult(ActivityResultContracts.PickVisualMedia()) { uri ->
        if (uri != null) readPicture(ctx, uri) { code -> if (code != null) m.code(code) else picture = "No pairing code in that picture." }
    }
    LaunchedEffect(Unit) { if (!allowed) ask.launch(Manifest.permission.CAMERA) }
    // Back from Android's settings: the camera may be allowed now.
    val life = LocalLifecycleOwner.current.lifecycle
    DisposableEffect(life) {
        val watch = LifecycleEventObserver { _, e ->
            if (e == Lifecycle.Event.ON_RESUME) allowed = granted()
        }
        life.addObserver(watch)
        onDispose { life.removeObserver(watch) }
    }
    Title("Scan the pairing code")
    Small("The box's admin page shows it under Clients, Add a client.")
    // At most half as high as the window: on a phone held wide the buttons stay in view.
    val room = LocalWindowInfo.current.containerDpSize.height / 2
    Surface(
        color = Color.Black,
        shape = MaterialTheme.shapes.large,
        modifier = Modifier.heightIn(max = maxOf(room, 160.dp)).aspectRatio(4f / 3f).clip(MaterialTheme.shapes.large),
    ) {
        Box(contentAlignment = Alignment.Center) {
            if (allowed) {
                CameraView(onCode = { m.code(it) }, onProblem = { problem = it }, onFresh = { problem = null }, failed = problem != null)
            }
            cameraText(allowed, refused, problem)?.let { Text(it, color = OnPicture, modifier = Modifier.padding(16.dp)) }
        }
    }
    scannerLine(allowed, problem, picture)?.let { Small(it, error = picture != null) }
    FlowRow(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        FilledTonalButton(onClick = {
            picture = null
            pick.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly))
        }) { Text("Choose a picture") }
        if (!allowed && refused) {
            OutlinedButton(onClick = {
                ctx.startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", ctx.packageName, null)))
            }) { Text("Open settings") }
        }
        OutlinedButton(onClick = m::closeSheet) { Text("Cancel") }
    }
}

/**
 * The camera's preview, with the frames read for a code. The camera runs only while the
 * app shows: it closes when the app goes to the background and opens again when it comes back.
 */
@Composable
private fun BoxScope.CameraView(onCode: (String) -> Unit, onProblem: (String) -> Unit, onFresh: () -> Unit, failed: Boolean) {
    val life = LocalLifecycleOwner.current.lifecycle
    var run by remember { mutableStateOf(CameraRun.at(life.currentState.isAtLeast(Lifecycle.State.RESUMED))) }
    DisposableEffect(life) {
        val watch = LifecycleEventObserver { _, e -> run = run.on(e) }
        life.addObserver(watch)
        onDispose { life.removeObserver(watch) }
    }
    if (run.shown) {
        // A message from an earlier session does not cover the new one.
        LaunchedEffect(run.session) { onFresh() }
        key(run.session) { CameraSession(onCode, onProblem) }
        if (failed) {
            FilledTonalButton(onClick = { run = run.again() }, modifier = Modifier.align(Alignment.BottomCenter).padding(12.dp)) { Text("Try again") }
        }
    }
}

@Composable
private fun CameraSession(onCode: (String) -> Unit, onProblem: (String) -> Unit) {
    val ctx = LocalContext.current
    val main = remember { Handler(Looper.getMainLooper()) }
    // The camera's size and turn, once it is open: the view draws the picture with them.
    var shape by remember { mutableStateOf<Triple<Int, Int, Int>?>(null) }
    var view by remember { mutableStateOf<TextureView?>(null) }
    val cam = remember {
        CameraScan(ctx, { c -> main.post { onCode(c) } }, { p -> main.post { onProblem(p) } }, { w, h, turn -> main.post { shape = Triple(w, h, turn) } })
    }
    DisposableEffect(Unit) {
        // A turn of 180° changes neither the size nor the configuration: only the display says so.
        val displays = ctx.getSystemService(DisplayManager::class.java)
        val turned = object : DisplayManager.DisplayListener {
            override fun onDisplayAdded(id: Int) {}
            override fun onDisplayRemoved(id: Int) {}
            override fun onDisplayChanged(id: Int) { view?.let { fit(it, shape) } }
        }
        displays?.registerDisplayListener(turned, main)
        onDispose {
            displays?.unregisterDisplayListener(turned)
            cam.stop()
        }
    }
    AndroidView(
        factory = { c ->
            TextureView(c).apply {
                view = this
                surfaceTextureListener = object : TextureView.SurfaceTextureListener {
                    override fun onSurfaceTextureAvailable(t: SurfaceTexture, w: Int, h: Int) = cam.start(t)
                    override fun onSurfaceTextureSizeChanged(t: SurfaceTexture, w: Int, h: Int) = fit(this@apply, shape)
                    override fun onSurfaceTextureDestroyed(t: SurfaceTexture): Boolean {
                        cam.stop()
                        return true
                    }
                    override fun onSurfaceTextureUpdated(t: SurfaceTexture) {}
                }
            }
        },
        // Again on each change of size or turn of the screen (the view is kept, not made again).
        update = { fit(it, shape) },
        modifier = Modifier.fillMaxSize(),
    )
}

/** Upright and not stretched: the camera's picture covers the view, the rest is cut off. */
private fun fit(v: TextureView, shape: Triple<Int, Int, Int>?) {
    val (w, h, turn) = shape ?: return
    if (v.width == 0 || v.height == 0) return
    val display = (v.display?.rotation ?: Surface.ROTATION_0) * 90
    val f = previewFit(v.width, v.height, w, h, turn, display)
    val cx = v.width / 2f
    val cy = v.height / 2f
    v.setTransform(
        Matrix().apply {
            postScale(f.sx, f.sy, cx, cy)
            postRotate(f.rotate, cx, cy)
            postScale(f.scale, f.scale, cx, cy)
        },
    )
}

/**
 * Camera2 on its own thread: the back camera to a preview and to an ImageReader for codes.
 * Codes are read on a second thread, so the camera thread never waits for a read. After
 * [stop], a camera that opens late is closed at once, and the thread ends when the camera has closed.
 */
private class CameraScan(
    private val ctx: Context,
    private val found: (String) -> Unit,
    private val problem: (String) -> Unit,
    private val sized: (Int, Int, Int) -> Unit,
) {
    private val thread = HandlerThread("tapkvm-camera").also { it.start() }
    private val handler = Handler(thread.looper)
    private val reading = Executors.newSingleThreadExecutor { r -> Thread(r, "tapkvm-qr") }
    private val busy = AtomicBoolean(false)
    private var camera: CameraDevice? = null
    private var session: CameraCaptureSession? = null
    private var reader: ImageReader? = null
    private var preview: Surface? = null
    private var luma = ByteArray(0)
    private var angle = 0
    private var last: String? = null

    /** Set on the camera thread by [stop]; read there only. */
    private var closed = false
    private var opening = false

    /** The preview's texture, for the next tries when the camera fails. */
    private var texture: SurfaceTexture? = null
    private val retry = CameraRetry()

    /** Which opening of the camera counts: a late answer of an earlier one changes nothing. */
    private var attempt = 0

    /**
     * The camera failed: open it again a few times before the user hears of it. The camera of an
     * earlier scanner may still be closing, another app may let it go, and some start slowly.
     */
    private fun failed(message: String) {
        if (closed) return
        release()
        val wait = retry.next()
        val t = texture
        if (wait == null || t == null) return problem(message)
        val mine = ++attempt
        handler.postDelayed({ if (!closed && mine == attempt) open(t) }, wait)
    }

    fun start(texture: SurfaceTexture) {
        handler.post { if (!closed) open(texture) }
    }

    fun stop() {
        handler.post {
            if (closed) return@post
            closed = true
            release()
            reading.shutdown()
            // A camera still opening is closed in onOpened; the thread ends after that.
            if (!opening) thread.quitSafely()
        }
    }

    private fun release() {
        try {
            session?.close()
            camera?.close()
        } catch (e: Exception) {
            Log.w("TapKVM", "camera close: $e")
        }
        reader?.close()
        preview?.release()
        session = null
        camera = null
        reader = null
        preview = null
    }

    private fun open(texture: SurfaceTexture) {
        this.texture = texture
        try {
            val manager = ctx.getSystemService(CameraManager::class.java)
            val ids = manager.cameraIdList
            val id = ids.firstOrNull { manager.getCameraCharacteristics(it).get(CameraCharacteristics.LENS_FACING) == CameraCharacteristics.LENS_FACING_BACK }
                ?: ids.firstOrNull() ?: return problem("This device has no camera.")
            val about = manager.getCameraCharacteristics(id)
            angle = about.get(CameraCharacteristics.SENSOR_ORIENTATION) ?: 0
            val sizes = about.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP)?.getOutputSizes(ImageFormat.YUV_420_888) ?: emptyArray()
            val (bw, bh) = pickSize(sizes.map { it.width to it.height })
            texture.setDefaultBufferSize(bw, bh)
            sized(bw, bh, angle)
            preview = Surface(texture)
            reader = ImageReader.newInstance(bw, bh, ImageFormat.YUV_420_888, 2).also { it.setOnImageAvailableListener(::frame, handler) }
            opening = true
            manager.openCamera(id, object : CameraDevice.StateCallback() {
                override fun onOpened(d: CameraDevice) {
                    opening = false
                    if (closed) {
                        d.close()
                        thread.quitSafely()
                        return
                    }
                    camera = d
                    configure(d)
                }
                override fun onDisconnected(d: CameraDevice) {
                    opening = false
                    d.close()
                    camera = null
                    if (closed) thread.quitSafely() else failed("The camera stopped (another app may use it). Select Try again.")
                }
                override fun onError(d: CameraDevice, error: Int) {
                    opening = false
                    d.close()
                    camera = null
                    if (closed) {
                        thread.quitSafely()
                        return
                    }
                    failed(if (error == ERROR_CAMERA_IN_USE || error == ERROR_MAX_CAMERAS_IN_USE) "Another app uses the camera." else "The camera could not start (error $error).")
                }
            }, handler)
        } catch (e: SecurityException) {
            opening = false
            failed("Camera access is off for TapKVM.")
        } catch (e: Exception) {
            opening = false
            Log.w("TapKVM", "camera: $e")
            failed("The camera could not start.")
        }
    }

    private fun configure(d: CameraDevice) {
        val r = reader ?: return
        val p = preview ?: return
        try {
            val outs = listOf(OutputConfiguration(p), OutputConfiguration(r.surface))
            d.createCaptureSession(SessionConfiguration(SessionConfiguration.SESSION_REGULAR, outs, { handler.post(it) }, object : CameraCaptureSession.StateCallback() {
                override fun onConfigured(s: CameraCaptureSession) {
                    if (closed) {
                        s.close()
                        return
                    }
                    session = s
                    try {
                        val b = d.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW)
                        b.addTarget(p)
                        b.addTarget(r.surface)
                        b.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE)
                        s.setRepeatingRequest(b.build(), null, handler)
                    } catch (e: Exception) {
                        // The camera closed or was taken between the steps.
                        Log.w("TapKVM", "camera request: $e")
                        failed("The camera stopped. Select Try again.")
                    }
                }
                override fun onConfigureFailed(s: CameraCaptureSession) {
                    failed("The camera could not be set up.")
                }
            }))
        } catch (e: Exception) {
            Log.w("TapKVM", "camera session: $e")
            failed("The camera could not be set up.")
        }
    }

    /** A new frame: its brightness plane goes to the reading thread, unless a read still runs. */
    private fun frame(r: ImageReader) {
        val img = r.acquireLatestImage() ?: return
        img.use {
            retry.picture()
            if (closed || !busy.compareAndSet(false, true)) return
            val y = it.planes[0]
            val buf = y.buffer
            if (luma.size != buf.remaining()) luma = ByteArray(buf.remaining())
            buf.get(luma)
            val frame = luma.copyOf()
            val (w, h, stride) = Triple(it.width, it.height, y.rowStride)
            try {
                reading.execute {
                    try {
                        val code = Engine.scanFrame(frame, w, h, stride, angle)
                        // The same text twice is not news: a code that is not a pairing code is
                        // reported once, and the scanner goes on reading.
                        if (code != null && code != last) {
                            last = code
                            found(code)
                        }
                    } catch (e: Throwable) {
                        // A failed read (a panic in the reader comes as an exception) skips the frame (Android audit, D177).
                        android.util.Log.w("TapKVM", "scanner: a frame was not read: ${e.javaClass.simpleName}")
                    } finally {
                        busy.set(false)
                    }
                }
            } catch (e: java.util.concurrent.RejectedExecutionException) {
                busy.set(false)
            }
        }
    }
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
        } catch (e: Throwable) {
            // Also a picture too big for memory, or a panic in the reader (Android audit, D177).
            Log.w("TapKVM", "picture not read: ${e.javaClass.simpleName}")
            null
        }
        main.post { done(code) }
    }
}
