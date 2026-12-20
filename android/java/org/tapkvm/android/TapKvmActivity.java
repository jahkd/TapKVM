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
import android.view.View;
import android.view.ViewGroup;
import android.view.inputmethod.BaseInputConnection;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputConnection;
import android.view.inputmethod.InputMethodManager;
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
    /** The phone's night mode (android-activity's copy of the configuration went stale). */
    static native void nativeNight(boolean yes);
    /** Back, while the app takes it (takeBack). */
    static native void nativeBack();
    /** The system bars, cut-out and keyboard, in pixels (android/src/safe_area.rs). */
    static native void nativeInsets(int left, int top, int right, int bottom);
    /** A camera frame's luma plane, and how far to turn it to be upright. */
    static native void nativeFrame(byte[] luma, int width, int height, int stride, int rotation);
    /** A picture's pixels (0xAARRGGBB); empty when it could not be read. */
    static native void nativePicture(int[] argb, int width, int height);
    /** The camera can't be used: 1 access refused, 2 it failed (detail says why). */
    static native void nativeCamera(int state, String detail);
    /** Text that the keyboard sent in one piece (its clipboard key, a suggestion, voice typing). */
    static native void nativeText(String text);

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

    /**
     * The view the keyboard types into. NativeActivity's own view gives the keyboard
     * no input connection. Without one, a keyboard drops text that it sends in one
     * piece: a clip from its clipboard, a suggestion, voice typing. This view gives
     * it a plain connection (TYPE_NULL, no editor). Single keys still come as key
     * events through NativeActivity's input queue. Text in one piece comes to
     * commitText, which gives it to the app. This works with any keyboard.
     */
    static final class ImeTarget extends View {
        ImeTarget(android.content.Context c) {
            super(c);
            setFocusable(true);
            setFocusableInTouchMode(true);
        }

        @Override
        public boolean onCheckIsTextEditor() {
            return true;
        }

        @Override
        public InputConnection onCreateInputConnection(EditorInfo out) {
            out.inputType = android.text.InputType.TYPE_NULL;
            out.imeOptions = EditorInfo.IME_FLAG_NO_FULLSCREEN | EditorInfo.IME_FLAG_NO_EXTRACT_UI;
            return new BaseInputConnection(this, false) {
                @Override
                public boolean commitText(CharSequence text, int newCursorPosition) {
                    if (text != null && text.length() > 0) {
                        nativeText(text.toString());
                    }
                    return true;
                }
            };
        }
    }

    private ImeTarget imeTarget;

    /** Show or hide the keyboard (a text field in the app has focus or not). */
    public void setIme(boolean show) {
        runOnUiThread(() -> {
            InputMethodManager imm = (InputMethodManager) getSystemService(INPUT_METHOD_SERVICE);
            if (imm == null || imeTarget == null) {
                return;
            }
            if (show) {
                imeTarget.requestFocus();
                imm.showSoftInput(imeTarget, 0);
            } else {
                imm.hideSoftInputFromWindow(imeTarget.getWindowToken(), 0);
            }
        });
    }

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        imeTarget = new ImeTarget(this);
        addContentView(imeTarget, new ViewGroup.LayoutParams(1, 1));
        // Android 15 draws apps targeting SDK 35+ edge to edge, and NativeActivity's
        // content rect then includes the status bar: pass the real insets on.
        getWindow().getDecorView().setOnApplyWindowInsetsListener((v, in) -> {
            android.graphics.Insets i = in.getInsets(android.view.WindowInsets.Type.systemBars()
                    | android.view.WindowInsets.Type.displayCutout()
                    | android.view.WindowInsets.Type.ime());
            nativeInsets(i.left, i.top, i.right, i.bottom);
            return v.onApplyWindowInsets(in);
        });
        reportNight(getResources().getConfiguration());
        cameraThread = new HandlerThread("tapkvm-camera");
        cameraThread.start();
        cameraHandler = new Handler(cameraThread.getLooper());
        handle(getIntent());
    }

    @Override
    public void onConfigurationChanged(android.content.res.Configuration c) {
        super.onConfigurationChanged(c);
        reportNight(c);
    }

    private static void reportNight(android.content.res.Configuration c) {
        int night = c.uiMode & android.content.res.Configuration.UI_MODE_NIGHT_MASK;
        nativeNight(night == android.content.res.Configuration.UI_MODE_NIGHT_YES);
    }

    // ------------------------------------------------------------ the kept token

    /** The Keystore key that seals device tokens (android/src/store.rs); it never leaves the Keystore. */
    private static final String TOKEN_KEY = "tapkvm-device-tokens";

    private static javax.crypto.SecretKey tokenKey() throws java.security.GeneralSecurityException, java.io.IOException {
        java.security.KeyStore ks = java.security.KeyStore.getInstance("AndroidKeyStore");
        ks.load(null);
        if (!ks.containsAlias(TOKEN_KEY)) {
            javax.crypto.KeyGenerator g = javax.crypto.KeyGenerator.getInstance(
                    android.security.keystore.KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore");
            g.init(new android.security.keystore.KeyGenParameterSpec.Builder(TOKEN_KEY,
                    android.security.keystore.KeyProperties.PURPOSE_ENCRYPT | android.security.keystore.KeyProperties.PURPOSE_DECRYPT)
                    .setBlockModes(android.security.keystore.KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(android.security.keystore.KeyProperties.ENCRYPTION_PADDING_NONE)
                    .setKeySize(256)
                    .build());
            g.generateKey();
        }
        return (javax.crypto.SecretKey) ks.getKey(TOKEN_KEY, null);
    }

    /** Put text (UTF-8) on the clipboard: Copy and Cut in the hold menu of a text field. */
    public void setClipText(byte[] utf8) {
        android.content.ClipboardManager cm = (android.content.ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
        if (cm != null) {
            cm.setPrimaryClip(android.content.ClipData.newPlainText("TapKVM", new String(utf8, java.nio.charset.StandardCharsets.UTF_8)));
        }
    }

    /** The clipboard's text as UTF-8 (empty when it holds none), for Paste in the hold menu. */
    public byte[] clipText() {
        android.content.ClipboardManager cm = (android.content.ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
        if (cm == null || !cm.hasPrimaryClip()) {
            return new byte[0];
        }
        android.content.ClipData c = cm.getPrimaryClip();
        if (c == null || c.getItemCount() == 0) {
            return new byte[0];
        }
        CharSequence t = c.getItemAt(0).coerceToText(this);
        return t == null ? new byte[0] : t.toString().getBytes(java.nio.charset.StandardCharsets.UTF_8);
    }

    /** AES-GCM with the Keystore key: the 12-byte IV, then the ciphertext and tag; null on failure. */
    public byte[] sealToken(byte[] plain) {
        try {
            javax.crypto.Cipher c = javax.crypto.Cipher.getInstance("AES/GCM/NoPadding");
            c.init(javax.crypto.Cipher.ENCRYPT_MODE, tokenKey());
            byte[] iv = c.getIV();
            byte[] ct = c.doFinal(plain);
            byte[] out = new byte[iv.length + ct.length];
            System.arraycopy(iv, 0, out, 0, iv.length);
            System.arraycopy(ct, 0, out, iv.length, ct.length);
            return out;
        } catch (java.security.GeneralSecurityException | java.io.IOException e) {
            android.util.Log.w("TapKVM", "sealing a token: " + e.getClass().getSimpleName());
            return null;
        }
    }

    /** The reverse of sealToken; null when it does not open (another key, or changed). */
    public byte[] unsealToken(byte[] sealed) {
        if (sealed == null || sealed.length < 13) {
            return null;
        }
        try {
            javax.crypto.Cipher c = javax.crypto.Cipher.getInstance("AES/GCM/NoPadding");
            c.init(javax.crypto.Cipher.DECRYPT_MODE, tokenKey(),
                    new javax.crypto.spec.GCMParameterSpec(128, sealed, 0, 12));
            return c.doFinal(sealed, 12, sealed.length - 12);
        } catch (java.security.GeneralSecurityException | java.io.IOException e) {
            android.util.Log.w("TapKVM", "opening a token: " + e.getClass().getSimpleName());
            return null;
        }
    }

    /** The app's palette backgrounds (crates/tapkvm-client/src/touch_theme.rs; a test keeps them equal). */
    private static final int LIGHT_BACKGROUND = 0xFFF6F8FA;
    private static final int DARK_BACKGROUND = 0xFF0B1015;

    /**
     * The theme on screen: the window behind the status and navigation bars and
     * their icons follow it. The XML theme is fixed when the activity starts, so
     * neither a night-mode change nor the app's own Light/Dark choice reached it.
     */
    public void setDark(boolean dark) {
        runOnUiThread(() -> {
            getWindow().setBackgroundDrawable(new android.graphics.drawable.ColorDrawable(dark ? DARK_BACKGROUND : LIGHT_BACKGROUND));
            int light = android.view.WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS
                    | android.view.WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
            android.view.WindowInsetsController bars = getWindow().getInsetsController();
            if (bars != null) {
                bars.setSystemBarsAppearance(dark ? 0 : light, light);
            }
        });
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        handle(intent);
    }

    /** Wi-Fi drops multicast replies unless an app holds this (boxes on this network, mDNS). */
    private android.net.wifi.WifiManager.MulticastLock multicast;

    @Override
    protected void onResume() {
        super.onResume();
        if (multicast == null) {
            android.net.wifi.WifiManager wifi =
                    (android.net.wifi.WifiManager) getApplicationContext().getSystemService(WIFI_SERVICE);
            if (wifi != null) {
                multicast = wifi.createMulticastLock("tapkvm-nearby");
                multicast.setReferenceCounted(false);
            }
        }
        if (multicast != null) {
            multicast.acquire();
        }
        if (wantCamera && hasCamera()) {
            cameraHandler.post(this::openCamera);
        }
    }

    @Override
    protected void onPause() {
        // Another app may need the camera; it comes back with onResume.
        cameraHandler.post(this::closeCamera);
        if (multicast != null) {
            multicast.release();
        }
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
        // Keep the component: NativeActivity's onCreate reads it when Android
        // restarts the activity, and a bare intent made that restart crash.
        setIntent(new Intent(Intent.ACTION_MAIN).setComponent(getComponentName()));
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

    /** Hands Back to the app (Android 13+; Android 16 sends apps no Back key). */
    private final android.window.OnBackInvokedCallback back = TapKvmActivity::nativeBack;
    private boolean backTaken;

    /**
     * Whether the app takes Back: true while something can close or go up; false
     * on the list with nothing open, where Android's Back leaves the app.
     */
    public void takeBack(boolean on) {
        runOnUiThread(() -> {
            if (on == backTaken) {
                return;
            }
            backTaken = on;
            if (on) {
                getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                        android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT, back);
            } else {
                getOnBackInvokedDispatcher().unregisterOnBackInvokedCallback(back);
            }
        });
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
