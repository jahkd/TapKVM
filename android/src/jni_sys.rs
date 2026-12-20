//! Android's side of the screens, through JNI: the Java activity
//! (android/java/org/tapkvm/android/TapKvmActivity.java) calls in with links,
//! camera frames, pictures and the camera's state; the app calls out for the
//! camera, the photo picker and the screen's orientation. Kept free of logic:
//! what it hands over is read by scan.rs and the screens (mock.rs), tested on the PC.

use crate::inbox;
use crate::mock::{Inbound, Request, scan};
use egui_winit::winit::platform::android::activity::AndroidApp;
use jni::EnvUnowned;
use jni::objects::{JByteArray, JClass, JIntArray, JObject, JString, JValue};
use jni::sys::jint;

type Policy = jni::errors::ThrowRuntimeExAndDefault;

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_tapkvm_android_TapKvmActivity_nativeLink<'l>(
    mut env: EnvUnowned<'l>,
    _class: JClass<'l>,
    link: JString<'l>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        inbox::post(Inbound::Link(link.try_to_string(env)?));
        Ok(())
    })
    .resolve::<Policy>()
}

/// The phone's night mode: when the activity starts and whenever it changes.
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_tapkvm_android_TapKvmActivity_nativeNight<'l>(
    _env: EnvUnowned<'l>,
    _class: JClass<'l>,
    yes: jni::sys::jboolean,
) {
    inbox::set_night(yes);
}

/// Text that the keyboard sent in one piece (its clipboard key, a suggestion, voice typing).
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_tapkvm_android_TapKvmActivity_nativeText<'l>(
    mut env: EnvUnowned<'l>,
    _class: JClass<'l>,
    text: JString<'l>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        inbox::post(Inbound::Text(text.try_to_string(env)?));
        Ok(())
    })
    .resolve::<Policy>()
}

/// Android's Back, while the app takes it (`takeBack`).
#[unsafe(no_mangle)]
pub extern "system" fn Java_org_tapkvm_android_TapKvmActivity_nativeBack<'l>(_env: EnvUnowned<'l>, _class: JClass<'l>) {
    inbox::post(Inbound::Back);
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_tapkvm_android_TapKvmActivity_nativeInsets<'l>(
    _env: EnvUnowned<'l>,
    _class: JClass<'l>,
    left: jint,
    top: jint,
    right: jint,
    bottom: jint,
) {
    crate::safe_area::set_insets([left, top, right, bottom]);
    inbox::repaint();
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_tapkvm_android_TapKvmActivity_nativeFrame<'l>(
    mut env: EnvUnowned<'l>,
    _class: JClass<'l>,
    luma: JByteArray<'l>,
    w: jint,
    h: jint,
    stride: jint,
    rotation: jint,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        let y = env.convert_byte_array(&luma)?;
        if let Some((view, codes)) = scan::camera_frame(&y, w.max(0) as usize, h.max(0) as usize, stride.max(0) as usize, rotation) {
            inbox::post(Inbound::Frame(view, codes));
        }
        Ok(())
    })
    .resolve::<Policy>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_tapkvm_android_TapKvmActivity_nativePicture<'l>(
    mut env: EnvUnowned<'l>,
    _class: JClass<'l>,
    argb: JIntArray<'l>,
    w: jint,
    h: jint,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        // The activity sends no pixels when it could not open the picture.
        if w <= 0 || h <= 0 {
            inbox::post(Inbound::PictureUnreadable);
            return Ok(());
        }
        let mut px = vec![0i32; argb.len(env)?];
        argb.get_region(env, 0, &mut px)?;
        inbox::post(Inbound::Picture(scan::picture(&px, w as usize, h as usize)));
        Ok(())
    })
    .resolve::<Policy>()
}

#[unsafe(no_mangle)]
pub extern "system" fn Java_org_tapkvm_android_TapKvmActivity_nativeCamera<'l>(
    mut env: EnvUnowned<'l>,
    _class: JClass<'l>,
    state: jint,
    detail: JString<'l>,
) {
    env.with_env(|env| -> jni::errors::Result<()> {
        inbox::post(if state == 1 { Inbound::CameraDenied } else { Inbound::CameraFailed(detail.try_to_string(env)?) });
        Ok(())
    })
    .resolve::<Policy>()
}

/// Call the activity (TapKvmActivity) from the app's thread.
fn on_activity(app: &AndroidApp, what: &str, f: impl FnOnce(&mut jni::Env, &JObject) -> jni::errors::Result<()>) {
    // SAFETY: android-activity hands out the process's JavaVM and this activity's
    // object; both outlive the app's main loop, which is where this runs.
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let r: Result<(), jni::errors::Error> = vm.attach_current_thread(|env| {
        // SAFETY: see above; the reference is used only inside this call.
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        f(env, &activity)
    });
    log::info!("tapkvm-android: {what}: {r:?}");
}

/// The clipboard's text (for Paste), or None when it holds none.
pub fn clip_text(app: &AndroidApp) -> Option<String> {
    // SAFETY: as in on_activity: the process's JavaVM and this activity's object.
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let r: jni::errors::Result<Vec<u8>> = vm.attach_current_thread(|env| {
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let out = env.call_method(&activity, jni::jni_str!("clipText"), jni::jni_sig!("()[B"), &[])?.l()?;
        let arr = env.cast_local::<JByteArray>(out)?;
        env.convert_byte_array(&arr)
    });
    match r.map(String::from_utf8) {
        Ok(Ok(t)) if !t.is_empty() => Some(t),
        Ok(_) => None,
        Err(e) => {
            log::warn!("tapkvm-android: clipboard: {e}");
            None
        }
    }
}

/// Put `text` on Android's clipboard (Copy and Cut in a text field).
pub fn set_clip_text(app: &AndroidApp, text: &str) {
    // SAFETY: as in on_activity: the process's JavaVM and this activity's object.
    let vm = unsafe { jni::JavaVM::from_raw(app.vm_as_ptr().cast()) };
    let r: jni::errors::Result<()> = vm.attach_current_thread(|env| {
        let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
        let bytes = env.byte_array_from_slice(text.as_bytes())?;
        env.call_method(&activity, jni::jni_str!("setClipText"), jni::jni_sig!("([B)V"), &[JValue::Object(&bytes)])?;
        Ok(())
    });
    if let Err(e) = r {
        log::warn!("tapkvm-android: clipboard: {e}");
    }
}

/// Carry out what the screens asked for.
pub fn request(app: &AndroidApp, r: &Request) {
    match r {
        Request::Camera(true) => {
            on_activity(app, "camera on", |env, a| env.call_method(a, jni::jni_str!("startScanner"), jni::jni_sig!("()V"), &[]).map(drop))
        }
        Request::Camera(false) => {
            on_activity(app, "camera off", |env, a| env.call_method(a, jni::jni_str!("stopScanner"), jni::jni_sig!("()V"), &[]).map(drop))
        }
        Request::PickPicture => {
            on_activity(app, "photo picker", |env, a| env.call_method(a, jni::jni_str!("pickPicture"), jni::jni_sig!("()V"), &[]).map(drop))
        }
        Request::Dark(on) => on_activity(app, &format!("dark {on}"), |env, a| {
            env.call_method(a, jni::jni_str!("setDark"), jni::jni_sig!("(Z)V"), &[JValue::Bool(*on)]).map(drop)
        }),
        Request::Ime(on) => on_activity(app, &format!("keyboard {on}"), |env, a| {
            env.call_method(a, jni::jni_str!("setIme"), jni::jni_sig!("(Z)V"), &[JValue::Bool(*on)]).map(drop)
        }),
        Request::LeaveApp => on_activity(app, "leave", |env, a| {
            env.call_method(a, jni::jni_str!("moveTaskToBack"), jni::jni_sig!("(Z)Z"), &[JValue::Bool(true)]).map(drop)
        }),
        Request::TakeBack(on) => on_activity(app, &format!("take back {on}"), |env, a| {
            env.call_method(a, jni::jni_str!("takeBack"), jni::jni_sig!("(Z)V"), &[JValue::Bool(*on)]).map(drop)
        }),
    }
}

/// Activity.setRequestedOrientation (NativeActivity has no Rust API for it).
pub fn set_orientation(app: &AndroidApp, orientation: i32) {
    on_activity(app, &format!("orientation {orientation}"), |env, a| {
        env.call_method(a, jni::jni_str!("setRequestedOrientation"), jni::jni_sig!("(I)V"), &[JValue::Int(orientation)]).map(drop)
    });
}

/// The device tokens kept on the phone, sealed with a key in Android's Keystore
/// (`TapKvmActivity.sealToken` / `unsealToken`, AES-GCM; store.rs).
pub struct KeystoreSealer(pub AndroidApp);

impl KeystoreSealer {
    fn call(&self, method: &'static str, data: &[u8]) -> Option<Vec<u8>> {
        // SAFETY: as in on_activity: the process's JavaVM and this activity's object.
        let vm = unsafe { jni::JavaVM::from_raw(self.0.vm_as_ptr().cast()) };
        let r: jni::errors::Result<Option<Vec<u8>>> = vm.attach_current_thread(|env| {
            let activity = unsafe { JObject::from_raw(env, self.0.activity_as_ptr().cast()) };
            let arg = env.byte_array_from_slice(data)?;
            let name = if method == "sealToken" { jni::jni_str!("sealToken") } else { jni::jni_str!("unsealToken") };
            let out = env.call_method(&activity, name, jni::jni_sig!("([B)[B"), &[JValue::Object(&arg)])?.l()?;
            if out.is_null() {
                return Ok(None);
            }
            let arr = env.cast_local::<JByteArray>(out)?;
            Ok(Some(env.convert_byte_array(&arr)?))
        });
        match r {
            Ok(v) => v,
            Err(e) => {
                log::warn!("tapkvm-android: {method}: {e}");
                None
            }
        }
    }
}

impl crate::store::Sealer for KeystoreSealer {
    fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
        self.call("sealToken", plain)
    }
    fn unseal(&self, sealed: &[u8]) -> Option<Vec<u8>> {
        self.call("unsealToken", sealed)
    }
}
