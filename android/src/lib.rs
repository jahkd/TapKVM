//! TapKVM for Android: what calls Android itself (D166). The screens are Kotlin
//! and Jetpack Compose (android/app). They call this library through JNI
//! (jni_sys.rs). The connections, the saved boxes, pairing, QR codes, the
//! picture and the sound are in crates/tapkvm-mobile, which the iPhone and iPad
//! app shares (D231).
//!
//! The APK: scripts/build-android.sh. Everything here but the test below builds
//! only for Android.

/// The video hardware of Android and the surface: only the calls.
#[cfg(target_os = "android")]
mod codec_sys;

/// JNI: the Kotlin `Engine` object's calls.
#[cfg(target_os = "android")]
mod jni_sys;

/// The Opus decoder and the sound device of Android: only the calls.
#[cfg(target_os = "android")]
mod sound_sys;

/// The tone of the engine's tests, for the tests on Android itself.
#[cfg(all(test, target_os = "android"))]
#[path = "../../crates/tapkvm-mobile/src/tone.rs"]
mod tone;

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
