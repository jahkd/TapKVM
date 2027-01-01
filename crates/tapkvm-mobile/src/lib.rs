//! The engine of the phone and tablet apps (D231): the connections, the pinned
//! certificates, the tunnel, the saved boxes, pairing, QR codes, recording, the
//! picture and the sound. The Android app (android/) and the iPhone and iPad app
//! (ios/) add only the calls of their system: the video hardware, the sound
//! device, the store for keys, and the way to the screens.
//!
//! All of it builds on a PC, where `cargo test -p tapkvm-mobile` tests it.

/// Which app runs the engine.
pub mod app;

/// The desktop client's certificate code (first contact shows the fingerprint; later ones pin it).
#[path = "../../tapkvm-client/src/tls.rs"]
#[allow(dead_code, deprecated)]
pub(crate) mod tls;

/// The key combinations a phone keyboard has no keys for (the desktop's Send keys menu).
#[path = "../../tapkvm-client/src/kvm_keys.rs"]
mod kvm_keys;

/// The box's admin page in the app (D185).
pub mod admin_page;

/// What the screens call.
pub mod engine;

/// The calls by name, for an app that reaches the engine through C.
pub mod calls;

/// Keys and text for the box.
pub mod keys;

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

/// The app's own update from GitHub (D171).
pub mod update;

/// Boxes on this network (mDNS).
pub mod nearby;

/// The boxes this phone knows, kept between runs.
pub mod store;

/// Whether each saved box answers (its chip on the list).
pub mod status;

/// Which decoder plays the stream (D215).
pub mod decoder;

/// The surface of the viewer: who may draw on it, and copying a picture into its buffer.
pub mod window;

/// The surface and its decoder between the threads: no call to video hardware stops the app.
pub mod surface;

/// Pictures of a hardware decoder that come in memory: where their colours are (D244).
pub mod memory;

/// The setups for the video hardware (setup.rs).
pub mod setup;

/// The desktop client's stand-in box (HTTPS and the stream WebSocket, played from a script).
#[cfg(test)]
#[path = "../../tapkvm-client/src/tests/fake_server.rs"]
mod fake_server;

#[cfg(test)]
mod tone;
