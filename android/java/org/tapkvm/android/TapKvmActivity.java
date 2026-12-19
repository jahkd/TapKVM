package org.tapkvm.android;

import android.Manifest;
import android.app.NativeActivity;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Bitmap;
import android.graphics.ImageDecoder;
import android.graphics.ImageFormat;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CaptureRequest;
import android.hardware.camera2.params.OutputConfiguration;
import android.hardware.camera2.params.SessionConfiguration;
import android.hardware.camera2.params.StreamConfigurationMap;
import android.media.Image;
import android.media.ImageReader;
import android.net.Uri;
import android.os.Bundle;
import android.os.Handler;
import android.os.HandlerThread;
import android.provider.MediaStore;
import android.util.Log;
import android.util.Size;
import java.nio.ByteBuffer;
import java.util.Collections;

/**
 * TapKVM's activity (docs/ANDROID.md): the Rust app runs as a NativeActivity;
 * this adds what Android offers only to Java. Links and pictures from other
 * apps, the camera permission, the camera's frames and the photo picker are
 * handed to Rust (android/src/jni_sys.rs), which reads the QR codes and draws
 * everything. No AndroidX or Play services: Android's own APIs only.
 */
public class TapKvmActivity extends NativeActivity {
    static {
        System.loadLibrary("c++_shared");
        System.loadLibrary("tapkvm_android");
    }

    private static final String TAG = "tapkvm-android";
    private static final int ASK_CAMERA = 1;
    private static final int PICK_PICTURE = 2;
    /** Pictures are read at most this large on their longer side. */
    private static final int PICTURE_MAX = 2000;

    /** A {@code tapkvm://} link, or text shared to TapKVM. */
    static native void nativeLink(String link);
    /** A camera frame's luma plane, and how far to turn it to be upright. */
    static native void nativeFrame(byte[] luma, int width, int height, int stride, int rotation);
    /** A picture's pixels (0xAARRGGBB); empty when it could not be read. */
    static native void nativePicture(int[] argb, int width, int height);
    /** The camera can't be used: 1 access refused, 2 it failed (detail says why). */
    static native void nativeCamera(int state, String detail);

    private HandlerThread cameraThread;
    private Handler cameraHandler;
    // Used only on the camera thread.
    private CameraDevice camera;
    private CameraCaptureSession session;
    private ImageReader reader;
    private int sensorAngle;
    private byte[] luma;
    /** The scanner is open (it may be paused while the app is in the background). */
    private volatile boolean wantCamera;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        cameraThread = new HandlerThread("tapkvm-camera");
        cameraThread.start();
        cameraHandler = new Handler(cameraThread.getLooper());
        handle(getIntent());
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        handle(intent);
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (wantCamera && hasCamera()) {
            cameraHandler.post(this::openCamera);
        }
    }

    @Override
    protected void onPause() {
        // Another app may need the camera; it comes back with onResume.
        cameraHandler.post(this::closeCamera);
        super.onPause();
    }

    @Override
    protected void onDestroy() {
        cameraHandler.post(this::closeCamera);
        cameraThread.quitSafely();
        super.onDestroy();
    }

    /** A link opened in TapKVM, or a picture or text shared to it. */
    private void handle(Intent intent) {
        if (intent == null) {
            return;
        }
        String action = intent.getAction();
        if (Intent.ACTION_VIEW.equals(action) && intent.getData() != null) {
            nativeLink(intent.getData().toString());
        } else if (Intent.ACTION_SEND.equals(action)) {
            Uri picture = intent.getParcelableExtra(Intent.EXTRA_STREAM, Uri.class);
            CharSequence text = intent.getCharSequenceExtra(Intent.EXTRA_TEXT);
            if (picture != null) {
                readPicture(picture);
            } else if (text != null) {
                nativeLink(text.toString());
            }
        }
        // Handled once: not again when Android recreates the activity.
        setIntent(new Intent(Intent.ACTION_MAIN));
    }

    // ------------------------------------------------------------ called from Rust

    /** Open the camera for the scanner, asking for access the first time. */
    public void startScanner() {
        wantCamera = true;
        runOnUiThread(() -> {
            if (hasCamera()) {
                cameraHandler.post(this::openCamera);
            } else {
                requestPermissions(new String[] {Manifest.permission.CAMERA}, ASK_CAMERA);
            }
        });
    }

    public void stopScanner() {
        wantCamera = false;
        cameraHandler.post(this::closeCamera);
    }

    /** Android's photo picker: the person chooses one picture; no storage access is needed. */
    public void pickPicture() {
        runOnUiThread(() -> startActivityForResult(new Intent(MediaStore.ACTION_PICK_IMAGES).setType("image/*"), PICK_PICTURE));
    }

    @Override
    public void onRequestPermissionsResult(int request, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(request, permissions, results);
        if (request != ASK_CAMERA) {
            return;
        }
        if (results.length > 0 && results[0] == PackageManager.PERMISSION_GRANTED) {
            if (wantCamera) {
                cameraHandler.post(this::openCamera);
            }
        } else {
            nativeCamera(1, "");
        }
    }

    @Override
    protected void onActivityResult(int request, int result, Intent data) {
        super.onActivityResult(request, result, data);
        if (request == PICK_PICTURE && result == RESULT_OK && data != null && data.getData() != null) {
            readPicture(data.getData());
        }
    }

    private boolean hasCamera() {
        return checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED;
    }

    // ------------------------------------------------------------ pictures

    /** Decode a picture (at most PICTURE_MAX on its longer side) off the UI thread, for Rust to read. */
    private void readPicture(Uri uri) {
        new Thread(() -> {
            try {
                ImageDecoder.Source source = ImageDecoder.createSource(getContentResolver(), uri);
                Bitmap bitmap = ImageDecoder.decodeBitmap(source, (decoder, info, src) -> {
                    int w = info.getSize().getWidth();
                    int h = info.getSize().getHeight();
                    int longer = Math.max(w, h);
                    if (longer > PICTURE_MAX) {
                        decoder.setTargetSize(Math.max(1, w * PICTURE_MAX / longer), Math.max(1, h * PICTURE_MAX / longer));
                    }
                    decoder.setAllocator(ImageDecoder.ALLOCATOR_SOFTWARE);
                });
                int w = bitmap.getWidth();
                int h = bitmap.getHeight();
                int[] argb = new int[w * h];
                bitmap.getPixels(argb, 0, w, 0, 0, w, h);
                bitmap.recycle();
                nativePicture(argb, w, h);
            } catch (Exception | OutOfMemoryError e) {
                Log.w(TAG, "picture not read: " + e);
                nativePicture(new int[0], 0, 0);
            }
        }, "tapkvm-picture").start();
    }

    // ------------------------------------------------------------ the camera (its own thread)

    private void openCamera() {
        if (camera != null || !wantCamera) {
            return;
        }
        try {
            CameraManager manager = getSystemService(CameraManager.class);
            String id = null;
            for (String c : manager.getCameraIdList()) {
                Integer facing = manager.getCameraCharacteristics(c).get(CameraCharacteristics.LENS_FACING);
                if (facing != null && facing == CameraCharacteristics.LENS_FACING_BACK) {
                    id = c;
                    break;
                }
                if (id == null) {
                    id = c;
                }
            }
            if (id == null) {
                nativeCamera(2, "this device has no camera");
                return;
            }
            CameraCharacteristics about = manager.getCameraCharacteristics(id);
            Integer angle = about.get(CameraCharacteristics.SENSOR_ORIENTATION);
            sensorAngle = angle == null ? 0 : angle;
            StreamConfigurationMap sizes = about.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
            Size size = nearest(sizes == null ? new Size[0] : sizes.getOutputSizes(ImageFormat.YUV_420_888));
            reader = ImageReader.newInstance(size.getWidth(), size.getHeight(), ImageFormat.YUV_420_888, 2);
            reader.setOnImageAvailableListener(this::onImage, cameraHandler);
            manager.openCamera(id, new CameraDevice.StateCallback() {
                @Override
                public void onOpened(CameraDevice device) {
                    camera = device;
                    startSession();
                }

                @Override
                public void onDisconnected(CameraDevice device) {
                    device.close();
                    camera = null;
                }

                @Override
                public void onError(CameraDevice device, int error) {
                    device.close();
                    camera = null;
                    nativeCamera(2, error == ERROR_CAMERA_IN_USE || error == ERROR_MAX_CAMERAS_IN_USE ? "it is in use by another app" : "error " + error);
                }
            }, cameraHandler);
        } catch (SecurityException e) {
            nativeCamera(1, "");
        } catch (Exception e) {
            Log.w(TAG, "camera: " + e);
            nativeCamera(2, String.valueOf(e.getMessage()));
        }
    }

    /** The output size nearest 1280×720: sharp enough for a code across a screen, quick to read. */
    private static Size nearest(Size[] sizes) {
        Size best = new Size(1280, 720);
        long bestGap = Long.MAX_VALUE;
        for (Size s : sizes) {
            long gap = Math.abs((long) s.getWidth() * s.getHeight() - 1280L * 720L);
            if (s.getWidth() <= 1920 && gap < bestGap) {
                best = s;
                bestGap = gap;
            }
        }
        return best;
    }

    private void startSession() {
        try {
            OutputConfiguration out = new OutputConfiguration(reader.getSurface());
            camera.createCaptureSession(new SessionConfiguration(SessionConfiguration.SESSION_REGULAR, Collections.singletonList(out),
                cameraHandler::post, new CameraCaptureSession.StateCallback() {
                    @Override
                    public void onConfigured(CameraCaptureSession s) {
                        if (camera == null) {
                            return;
                        }
                        session = s;
                        try {
                            CaptureRequest.Builder b = camera.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW);
                            b.addTarget(reader.getSurface());
                            b.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE);
                            s.setRepeatingRequest(b.build(), null, cameraHandler);
                        } catch (Exception e) {
                            nativeCamera(2, String.valueOf(e.getMessage()));
                        }
                    }

                    @Override
                    public void onConfigureFailed(CameraCaptureSession s) {
                        nativeCamera(2, "the camera could not be set up");
                    }
                }));
        } catch (Exception e) {
            nativeCamera(2, String.valueOf(e.getMessage()));
        }
    }

    /** The newest frame: its luma plane to Rust, turned by the sensor's angle less the screen's. */
    private void onImage(ImageReader r) {
        Image img = r.acquireLatestImage();
        if (img == null) {
            return;
        }
        try {
            Image.Plane y = img.getPlanes()[0];
            ByteBuffer buf = y.getBuffer();
            int n = buf.remaining();
            if (luma == null || luma.length != n) {
                luma = new byte[n];
            }
            buf.get(luma);
            int screen = getDisplay() == null ? 0 : getDisplay().getRotation() * 90;
            nativeFrame(luma, img.getWidth(), img.getHeight(), y.getRowStride(), (sensorAngle - screen + 360) % 360);
        } finally {
            img.close();
        }
    }

    private void closeCamera() {
        if (session != null) {
            session.close();
            session = null;
        }
        if (camera != null) {
            camera.close();
            camera = null;
        }
        if (reader != null) {
            reader.close();
            reader = null;
        }
    }
}
