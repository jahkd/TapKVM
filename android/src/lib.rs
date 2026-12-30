//! TapKVM for Android: the Rust engine behind the native app (D166). The
//! screens are Kotlin and Jetpack Compose (android/app); they call this
//! library through JNI (jni_sys.rs) for the connections, the pinned
//! certificates, the tunnel, the saved boxes, pairing, QR codes and the
//! picture.
//!
//! The APK: scripts/build-android.sh. Everything but the JNI layer and the
//! window drawing builds on a PC, where `cargo test -p tapkvm-android` tests it.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

/// The desktop client's certificate code (first contact shows the fingerprint; later ones pin it).
#[path = "../../crates/tapkvm-client/src/tls.rs"]
#[allow(dead_code, deprecated)]
pub(crate) mod tls;

/// The key combinations a phone keyboard has no keys for (the desktop's Send keys menu).
#[path = "../../crates/tapkvm-client/src/kvm_keys.rs"]
mod kvm_keys;

/// The box's admin page in the app (D185).
pub mod admin_page;

/// What the Kotlin screens call.
pub mod engine;

/// Keys and text for the box.
mod keys;

/// The stream to a box.
pub mod live;

/// Pairing links and pairing.
pub mod pairing;

/// Recording the open stream (D227).
pub mod recording;

/// QR codes from the camera or a picture.
pub mod scan;

/// The sound of a stream (D226).
pub mod sound;

#[cfg(target_os = "android")]
mod sound_sys;

/// The app's own update from GitHub (D171).
pub mod update;

/// Boxes on this network (mDNS).
mod nearby;

/// The boxes this phone knows, kept between runs.
mod store;

/// Whether each saved box answers (its chip on the list).
mod status;

/// Which decoder plays the stream (D215).
pub mod decoder;

/// The surface of the viewer: who may draw on it, and copying a picture into its buffer.
mod window;

/// The surface and its decoder between the threads: no call to video hardware stops the app.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
mod surface;

/// The video hardware of Android and the surface: only the calls.
#[cfg(target_os = "android")]
mod codec_sys;

/// JNI: the Kotlin `Engine` object's calls.
#[cfg(target_os = "android")]
mod jni_sys;

/// The desktop client's stand-in box (HTTPS and the stream WebSocket, played from a script).
#[cfg(test)]
#[path = "../../crates/tapkvm-client/src/tests/fake_server.rs"]
mod fake_server;

/// The build of this library: a panic must reach Kotlin as an exception (jni_sys.rs
/// catches it), not end the app, so the Android profile unwinds while the others abort.
#[cfg(test)]
mod build_tests {
    #[test]
    fn the_android_library_unwinds_panics() {
        let cargo = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../Cargo.toml")).unwrap();
        let profile = cargo.split("[profile.release-android]").nth(1).expect("a [profile.release-android] in Cargo.toml");
        let profile = profile.split("\n[").next().unwrap();
        assert!(profile.contains("inherits = \"release\""), "{profile}");
        assert!(profile.contains("panic = \"unwind\""), "{profile}");
        let script = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../scripts/build-android.sh")).unwrap();
        let build = script.lines().find(|l| l.starts_with("cargo ndk --link-libcxx-shared")).expect("the build line");
        assert!(build.contains("--profile release-android") && !build.contains("--release"), "{build}");
    }
}
