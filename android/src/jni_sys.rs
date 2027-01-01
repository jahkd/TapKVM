//! JNI: the Kotlin `Engine` object (android/app/src/main/kotlin/org/tapkvm/android/Engine.kt)
//! calls these. No logic here: each call hands its arguments to engine.rs,
//! scan.rs or the window and gives the answer back. Calls that wait on the
//! network run their network part without the engine's lock, so the screen's
//! quick calls never wait for them.

use crate::codec_sys::Window;
use jni::objects::{Global, JByteArray, JIntArray, JObject, JString, JValue};
use jni::sys::{jboolean, jfloat, jint};
use jni::{EnvUnowned, JavaVM};
use std::sync::{Mutex, OnceLock};
use tapkvm_mobile::decoder::{AUTOMATIC_USES_HARDWARE, Choice};
use tapkvm_mobile::engine::{self, Engine};
use tapkvm_mobile::store::Sealer;
use tapkvm_mobile::{admin_page, live, pairing, scan};

type Policy = jni::errors::ThrowRuntimeExAndDefault;

static ENGINE: OnceLock<Mutex<Engine>> = OnceLock::new();
static WINDOW: OnceLock<Window> = OnceLock::new();

fn window() -> &'static Window {
    WINDOW.get_or_init(Window::default)
}

/// Run `f` on the engine. Before `start`, the calls do nothing and give the default answer.
fn with<T: Default>(f: impl FnOnce(&mut Engine) -> T) -> T {
    match ENGINE.get() {
        Some(e) => f(&mut e.lock().unwrap_or_else(|e| e.into_inner())),
        None => T::default(),
    }
}

/// The Kotlin sealer (KeystoreSealer), called from any thread.
struct JniSealer {
    vm: JavaVM,
    obj: Global<JObject<'static>>,
}

impl JniSealer {
    fn call(&self, seal: bool, data: &[u8]) -> Option<Vec<u8>> {
        let r: jni::errors::Result<Option<Vec<u8>>> = self.vm.attach_current_thread(|env| {
            let arg = env.byte_array_from_slice(data)?;
            let name = if seal { jni::jni_str!("seal") } else { jni::jni_str!("unseal") };
            let out = env.call_method(&self.obj, name, jni::jni_sig!("([B)[B"), &[JValue::Object(&arg)])?.l()?;
            if out.is_null() {
                return Ok(None);
            }
            let arr = env.cast_local::<JByteArray>(out)?;
            Ok(Some(env.convert_byte_array(&arr)?))
        });
        r.unwrap_or_else(|e| {
            log::warn!("tapkvm-android: sealer: {e}");
            None
        })
    }
}

impl Sealer for JniSealer {
    fn seal(&self, plain: &[u8]) -> Option<Vec<u8>> {
        self.call(true, plain)
    }
    fn unseal(&self, sealed: &[u8]) -> Option<Vec<u8>> {
        self.call(false, sealed)
    }
}

macro_rules! export {
    ($name:ident, |$env:ident $(, $arg:ident : $ty:ty)*| -> $ret:ty $body:block) => {
        #[unsafe(no_mangle)]
        pub extern "system" fn $name<'l>(mut env: EnvUnowned<'l>, _this: JObject<'l> $(, $arg: $ty)*) -> $ret {
            env.with_env(|$env| -> jni::errors::Result<$ret> { $body }).resolve::<Policy>()
        }
    };
}

/// A Rust string for Kotlin.
fn out<'l>(env: &mut jni::Env<'l>, s: String) -> jni::errors::Result<JString<'l>> {
    env.new_string(s)
}

fn text(env: &mut jni::Env, s: &JString) -> jni::errors::Result<String> {
    s.try_to_string(env)
}

export!(Java_org_tapkvm_android_Engine_start, |env,
                                               dir: JString<'l>,
                                               sealer: JObject<'l>,
                                               model: JString<'l>,
                                               device: JString<'l>|
 -> () {
    android_logger::init_once(android_logger::Config::default().with_max_level(log::LevelFilter::Info));
    tapkvm_mobile::app::set(tapkvm_mobile::app::App { system: "Android", version: env!("CARGO_PKG_VERSION") });
    let (dir, model) = (text(env, &dir)?, text(env, &model)?);
    tapkvm_mobile::app::describe(text(env, &device)?);
    let sealer = JniSealer { vm: env.get_java_vm()?, obj: env.new_global_ref(sealer)? };
    let sink: live::Sink = std::sync::Arc::new(window().clone());
    tapkvm_reach::route::set_finder(std::sync::Arc::new(|fp, full| tapkvm_mobile::nearby::find(fp, full).unwrap_or_default()));
    ENGINE.get_or_init(|| {
        let mut e = Engine::new(Some(std::path::Path::new(&dir).join("boxes.json")), Box::new(sealer), sink);
        e.name_device(&model);
        e.sound = std::sync::Arc::new(tapkvm_mobile::sound::Sound::new(Box::new(crate::sound_sys::Android)));
        Mutex::new(e)
    });
    Ok(())
});

export!(Java_org_tapkvm_android_Engine_surface, |env, surface: JObject<'l>| -> () {
    let w = if surface.is_null() {
        None
    } else {
        // SAFETY: a live android.view.Surface from the SurfaceView's callback; the
        // window takes its own reference to it.
        unsafe { ndk::native_window::NativeWindow::from_surface(env.get_raw().cast(), surface.as_raw().cast()) }
    };
    window().set(w);
    Ok(())
});

export!(Java_org_tapkvm_android_Engine_videoHardware, |env, limits: JString<'l>| -> () {
    let t = text(env, &limits)?;
    with(|e| e.decoding.set_caps(&t));
    Ok(())
});

export!(Java_org_tapkvm_android_Engine_sound, |_env, on: jboolean, volume: jint| -> () {
    with(|e| e.sound.set(on, u32::try_from(volume).unwrap_or(0)));
    Ok(())
});

export!(Java_org_tapkvm_android_Engine_shareDetails, |_env, on: jboolean| -> () {
    with(|e| e.decoding.share.store(on, std::sync::atomic::Ordering::Relaxed));
    Ok(())
});

export!(Java_org_tapkvm_android_Engine_videoDecoding, |env, choice: JString<'l>| -> () {
    let c = Choice::named(&text(env, &choice)?);
    with(|e| e.decoding.choose(c));
    Ok(())
});

export!(Java_org_tapkvm_android_Engine_look, |env, screen: JIntArray<'l>| -> JString<'l> {
    // The app sends 32 × 18 pixels.
    let mut px = vec![0i32; screen.len(env)?.min(4096)];
    screen.get_region(env, 0, &mut px)?;
    out(env, with(|e| e.decoding.look(&px)).into())
});

export!(Java_org_tapkvm_android_Engine_automaticUsesHardware, |_env| -> jboolean { Ok(AUTOMATIC_USES_HARDWARE) });

export!(Java_org_tapkvm_android_Engine_scanFrame, |env, luma: JByteArray<'l>, w: jint, h: jint, stride: jint, rot: jint| -> JString<'l> {
    let y = env.convert_byte_array(&luma)?;
    let code = scan::camera_frame(&y, w.max(0) as usize, h.max(0) as usize, stride.max(0) as usize, rot)
        .and_then(|(_, codes)| codes.into_iter().find(|c| pairing::is_link(c)));
    match code {
        Some(c) => out(env, c),
        None => Ok(JString::null()),
    }
});

export!(Java_org_tapkvm_android_Engine_scanPicture, |env, argb: JIntArray<'l>, w: jint, h: jint| -> JString<'l> {
    if w <= 0 || h <= 0 {
        return Ok(JString::null());
    }
    let mut px = vec![0i32; argb.len(env)?];
    argb.get_region(env, 0, &mut px)?;
    match scan::picture(&px, w as usize, h as usize).into_iter().find(|c| pairing::is_link(c)) {
        Some(c) => out(env, c),
        None => Ok(JString::null()),
    }
});

export!(Java_org_tapkvm_android_Engine_boxes, |env| -> JString<'l> {
    let s = with(|e| e.boxes());
    out(env, s)
});
export!(Java_org_tapkvm_android_Engine_nearby, |env| -> JString<'l> {
    let s = with(|e| e.nearby());
    out(env, s)
});
export!(Java_org_tapkvm_android_Engine_watch, |_env, on: jboolean| -> () {
    with(|e| e.watch(on));
    Ok(())
});
export!(Java_org_tapkvm_android_Engine_refresh, |_env| -> () {
    with(|e| e.refresh());
    Ok(())
});

export!(Java_org_tapkvm_android_Engine_contact, |env, address: JString<'l>| -> JString<'l> {
    let a = text(env, &address)?;
    out(env, Engine::contact(&a))
});

export!(Java_org_tapkvm_android_Engine_trust, |env, address: JString<'l>, name: JString<'l>, fp: JString<'l>| -> JString<'l> {
    let (a, n, f) = (text(env, &address)?, text(env, &name)?, text(env, &fp)?);
    let r = with(|e| e.trust(&a, &n, &f));
    out(env, r)
});

export!(Java_org_tapkvm_android_Engine_signIn, |env,
                                                address: JString<'l>,
                                                user: JString<'l>,
                                                password: JString<'l>,
                                                code: JString<'l>|
 -> JString<'l> {
    let (a, u, p, c) = (text(env, &address)?, text(env, &user)?, text(env, &password)?, text(env, &code)?);
    let r = ENGINE.get().map(|e| tapkvm_mobile::calls::sign_in(e, &a, &u, &p, &c)).unwrap_or_default();
    out(env, r)
});

export!(Java_org_tapkvm_android_Engine_pairCode, |env, address: JString<'l>, code: JString<'l>| -> JString<'l> {
    let (a, c) = (text(env, &address)?, text(env, &code)?);
    let r = ENGINE.get().map(|e| tapkvm_mobile::calls::pair_code(e, &a, &c)).unwrap_or_default();
    out(env, r)
});

export!(Java_org_tapkvm_android_Engine_hold, |env, code: JString<'l>, down: jboolean| -> () {
    let c = text(env, &code)?;
    with(|e| e.hold(&c, down));
    Ok(())
});

export!(Java_org_tapkvm_android_Engine_keysUp, |_env| -> () {
    with(|e| e.keys_up());
    Ok(())
});

export!(Java_org_tapkvm_android_Engine_deviceName, |env| -> JString<'l> {
    let s = with(|e| e.device_name());
    out(env, s)
});

export!(Java_org_tapkvm_android_Engine_pairLink, |env, t: JString<'l>| -> JString<'l> {
    let t = text(env, &t)?;
    let s = with(|e| e.pair_link(&t));
    out(env, s)
});

export!(Java_org_tapkvm_android_Engine_newPairing, |_env| -> jint { Ok(with(|e| e.new_pairing())) });

export!(Java_org_tapkvm_android_Engine_pair, |env, t: JString<'l>, device: JString<'l>, no: jint| -> JString<'l> {
    let (t, d) = (text(env, &t)?, text(env, &device)?);
    let r = ENGINE.get().map(|e| engine::pair(e, &t, &d, no)).unwrap_or_default();
    out(env, r)
});

export!(Java_org_tapkvm_android_Engine_edit, |env, address: JString<'l>, name: JString<'l>, tunnel: JString<'l>| -> JString<'l> {
    let (a, n, t) = (text(env, &address)?, text(env, &name)?, text(env, &tunnel)?);
    let r = with(|e| e.edit(&a, &n, &t));
    out(env, r)
});

export!(Java_org_tapkvm_android_Engine_remove, |env, address: JString<'l>| -> () {
    let a = text(env, &address)?;
    with(|e| e.remove(&a));
    Ok(())
});

export!(Java_org_tapkvm_android_Engine_open, |env, address: JString<'l>| -> JString<'l> {
    let a = text(env, &address)?;
    let r = with(|e| e.open(&a));
    out(env, r)
});

export!(Java_org_tapkvm_android_Engine_close, |_env| -> () {
    with(|e| e.close());
    Ok(())
});

export!(Java_org_tapkvm_android_Engine_record, |env, name: JString<'l>| -> JString<'l> {
    let n = text(env, &name)?;
    let r = with(|e| e.record(&n));
    out(env, r)
});

export!(Java_org_tapkvm_android_Engine_stopRecording, |env| -> JString<'l> {
    let r = with(|e| e.stop_recording());
    out(env, r)
});

export!(Java_org_tapkvm_android_Engine_stream, |env| -> JString<'l> {
    let s = with(|e| e.stream());
    out(env, s)
});

export!(Java_org_tapkvm_android_Engine_pointer, |_env, x: jfloat, y: jfloat, buttons: jint, wheel: jint| -> () {
    with(|e| e.pointer(x, y, buttons.clamp(0, 255) as u8, wheel.clamp(-127, 127) as i8));
    Ok(())
});

export!(Java_org_tapkvm_android_Engine_moved, |_env, dx: jint, dy: jint, buttons: jint, wheel: jint| -> () {
    with(|e| e.moved(dx, dy, buttons.clamp(0, 255) as u8, wheel.clamp(-127, 127) as i8));
    Ok(())
});

export!(Java_org_tapkvm_android_Engine_playMacro, |env, name: JString<'l>| -> () {
    let name = text(env, &name)?;
    with(|e| e.play_macro(&name));
    Ok(())
});

export!(Java_org_tapkvm_android_Engine_rehome, |_env| -> () {
    with(|e| e.rehome());
    Ok(())
});

export!(Java_org_tapkvm_android_Engine_power, |env, action: JString<'l>| -> () {
    let action = text(env, &action)?;
    with(|e| e.power(&action));
    Ok(())
});

export!(Java_org_tapkvm_android_Engine_tune, |env, mouse: JString<'l>, quality: JString<'l>| -> () {
    let (mouse, quality) = (text(env, &mouse)?, text(env, &quality)?);
    with(|e| e.tune(&mouse, &quality));
    Ok(())
});

export!(Java_org_tapkvm_android_Engine_details, |env| -> JString<'l> {
    let s = with(|e| e.details());
    out(env, s)
});

export!(Java_org_tapkvm_android_Engine_control, |_env, take: jboolean| -> () {
    with(|e| e.control(take));
    Ok(())
});
export!(Java_org_tapkvm_android_Engine_specialKeys, |env| -> JString<'l> {
    let s = with(|e| e.special_keys());
    out(env, s)
});
export!(Java_org_tapkvm_android_Engine_sendSpecial, |_env, i: jint| -> () {
    with(|e| e.send_special(i.max(0) as usize));
    Ok(())
});

fn sticky(s: &str) -> Vec<String> {
    s.split(',').filter(|c| !c.is_empty()).map(str::to_string).collect()
}

export!(Java_org_tapkvm_android_Engine_keyJoined, |env, code: JString<'l>, held: JString<'l>| -> () {
    let (c, h) = (text(env, &code)?, text(env, &held)?);
    with(|e| e.key(&c, &sticky(&h)));
    Ok(())
});

export!(Java_org_tapkvm_android_Engine_typedJoined, |env, t: JString<'l>, held: JString<'l>| -> () {
    let (t, h) = (text(env, &t)?, text(env, &held)?);
    with(|e| e.typed(&t, &sticky(&h)));
    Ok(())
});

export!(Java_org_tapkvm_android_Engine_text, |env, t: JString<'l>| -> () {
    let t = text(env, &t)?;
    with(|e| e.text(&t));
    Ok(())
});

export!(Java_org_tapkvm_android_Engine_keyframe, |_env| -> () {
    with(|e| e.keyframe());
    Ok(())
});
export!(Java_org_tapkvm_android_Engine_postponeRestart, |_env| -> () {
    with(|e| e.postpone_restart());
    Ok(())
});
export!(Java_org_tapkvm_android_Engine_diagnostics, |env| -> JString<'l> {
    let s = with(|e| e.diagnostics());
    out(env, s)
});

// The box's admin page (D185). Network, but for close: call them off the main thread.

export!(Java_org_tapkvm_android_Engine_adminPage, |env, address: JString<'l>| -> JString<'l> {
    let a = text(env, &address)?;
    out(env, admin_page::status(with(|e| e.saved(&a))))
});

export!(Java_org_tapkvm_android_Engine_adminPageRemote, |env,
                                                         address: JString<'l>,
                                                         on: jboolean,
                                                         kind: JString<'l>,
                                                         answer: JString<'l>|
 -> JString<'l> {
    let (a, k, t) = (text(env, &address)?, text(env, &kind)?, text(env, &answer)?);
    out(env, admin_page::set_remote(with(|e| e.saved(&a)), on, &k, &t))
});

export!(Java_org_tapkvm_android_Engine_adminPageOpen, |env, address: JString<'l>, kind: JString<'l>, answer: JString<'l>| -> JString<'l> {
    let (a, k, t) = (text(env, &address)?, text(env, &kind)?, text(env, &answer)?);
    out(env, admin_page::open(with(|e| e.saved(&a)), &k, &t))
});

export!(Java_org_tapkvm_android_Engine_adminPageClose, |_env| -> () {
    admin_page::close();
    Ok(())
});

// The app's own update (D171). Network: call them off the main thread.

static OFFER: std::sync::Mutex<Option<tapkvm_mobile::update::Offer>> = std::sync::Mutex::new(None);

export!(Java_org_tapkvm_android_Engine_updateFind, |env| -> JString<'l> {
    let dev = cfg!(feature = "samples");
    let found = if dev {
        Err(tapkvm_mobile::update::NO_DEV_UPDATES.to_string())
    } else {
        tapkvm_mobile::update::find(tapkvm_mobile::update::BUILT_IN_REPO, env!("CARGO_PKG_VERSION"), dev)
    };
    let r = match found {
        Ok(Some(o)) => {
            let j = serde_json::json!({ "version": o.version }).to_string();
            *OFFER.lock().unwrap_or_else(|e| e.into_inner()) = Some(o);
            j
        }
        Ok(None) => "{}".to_string(),
        Err(e) => serde_json::json!({ "error": e }).to_string(),
    };
    out(env, r)
});

export!(Java_org_tapkvm_android_Engine_updateDownload, |env, dir: JString<'l>| -> JString<'l> {
    let dir = text(env, &dir)?;
    let offer = OFFER.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let r = match offer {
        None => serde_json::json!({ "error": "No update was found." }).to_string(),
        Some(o) => match tapkvm_mobile::update::download(&o, std::path::Path::new(&dir)) {
            Ok(p) => serde_json::json!({ "path": p.to_string_lossy(), "version": o.version }).to_string(),
            Err(e) => serde_json::json!({ "error": e }).to_string(),
        },
    };
    out(env, r)
});
