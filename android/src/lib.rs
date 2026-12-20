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

/// What the Kotlin screens call.
pub mod engine;

/// Keys and text for the box.
mod keys;

/// The stream to a box.
pub mod live;

/// Pairing links and pairing.
pub mod pairing;

/// QR codes from the camera or a picture.
pub mod scan;

/// Boxes on this network (mDNS).
mod nearby;

/// The boxes this phone knows, kept between runs.
mod store;

/// Whether each saved box answers (its chip on the list).
mod status;

/// Copying a picture into a window buffer.
mod window;

/// JNI: the Kotlin `Engine` object's calls.
#[cfg(target_os = "android")]
mod jni_sys;

/// The desktop client's stand-in box (HTTPS and the stream WebSocket, played from a script).
#[cfg(test)]
#[path = "../../crates/tapkvm-client/src/tests/fake_server.rs"]
mod fake_server;
