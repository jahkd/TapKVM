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
    }
}

/// Activity.setRequestedOrientation (NativeActivity has no Rust API for it).
pub fn set_orientation(app: &AndroidApp, orientation: i32) {
    on_activity(app, &format!("orientation {orientation}"), |env, a| {
        env.call_method(a, jni::jni_str!("setRequestedOrientation"), jni::jni_sig!("(I)V"), &[JValue::Int(orientation)]).map(drop)
    });
}
