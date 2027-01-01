//! The calls of the screens by name, with JSON text (D231). An app whose language has no JNI
//! uses this one function: the iPhone and iPad app through C (ios/src). The names and the
//! arguments are those of the Kotlin `Engine` (android/app). The answers are the same too.
//!
//! The calls marked "network" wait for the box: an app makes them off its main thread. They
//! do not hold the engine while they wait, so that the quick calls of the screens go on.

use crate::decoder::{AUTOMATIC_USES_HARDWARE, Choice};
use crate::engine::{self, Engine};
use crate::store::Saved;
use crate::{admin_page, live, pairing};
use serde_json::{Value, json};
use std::sync::Mutex;

/// The arguments of a call: a JSON object. A missing one is empty, 0 or `false`.
struct Args(Value);

impl Args {
    fn text(&self, name: &str) -> &str {
        self.0[name].as_str().unwrap_or_default()
    }
    fn on(&self, name: &str) -> bool {
        self.0[name].as_bool().unwrap_or(false)
    }
    fn number(&self, name: &str) -> f64 {
        self.0[name].as_f64().unwrap_or(0.0)
    }
    fn whole(&self, name: &str) -> i32 {
        self.number(name) as i32
    }
    fn buttons(&self) -> u8 {
        self.whole("buttons").clamp(0, 255) as u8
    }
    fn wheel(&self) -> i8 {
        self.whole("wheel").clamp(-127, 127) as i8
    }
    fn list(&self, name: &str) -> Vec<String> {
        self.0[name].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_string)).collect()
    }
}

/// Sign in to a saved box (network): "" when done, else the reason.
pub fn sign_in(engine: &Mutex<Engine>, address: &str, user: &str, password: &str, code: &str) -> String {
    sign_in_with(engine, address, |b, device| live::sign_in(&b.addr, &b.fp, user, password, code, device))
}

/// Sign in to a saved box with the 6 digits of a pairing code (network). They go only to the
/// certificate that the person accepted.
pub fn pair_code(engine: &Mutex<Engine>, address: &str, code: &str) -> String {
    sign_in_with(engine, address, |b, device| {
        let link = pairing::typed(&b.addr, &b.fp, b.tunnel.clone(), code)?;
        Ok(pairing::pair(&link, device)?.token)
    })
}

fn sign_in_with(engine: &Mutex<Engine>, address: &str, token: impl FnOnce(&Saved, &str) -> Result<String, String>) -> String {
    let lock = || engine.lock().unwrap_or_else(|e| e.into_inner());
    let (saved, device) = {
        let e = lock();
        (e.saved(address), e.device_name())
    };
    let Some(b) = saved else { return "This box is not on the list.".into() };
    match token(&b, &device) {
        Ok(token) => {
            let not_kept = lock().signed_in(b.clone(), token.clone());
            if !not_kept.is_empty()
                && let Err(e) = live::sign_out(&b.addr, &b.fp, &token)
            {
                log::warn!("tapkvm: a sign-in that is not kept is not ended on the box: {e}");
            }
            not_kept
        }
        Err(e) => e,
    }
}

/// Make the call `name` with `args` (a JSON object). `None`: there is no call with this name.
pub fn call(engine: &Mutex<Engine>, name: &str, args: &str) -> Option<String> {
    let a = Args(serde_json::from_str(args).unwrap_or(Value::Null));
    let lock = || engine.lock().unwrap_or_else(|e| e.into_inner());
    // Calls without an answer.
    match name {
        "watch" => lock().watch(a.on("on")),
        "refresh" => lock().refresh(),
        // Only iOS: there the app searches (D231).
        "found" => lock().found(a.text("boxes")),
        "remove" => lock().remove(a.text("address")),
        "videoHardware" => lock().decoding.set_caps(a.text("limits")),
        "videoDecoding" => lock().decoding.choose(Choice::named(a.text("choice"))),
        "shareDetails" => lock().decoding.share.store(a.on("on"), std::sync::atomic::Ordering::Relaxed),
        "sound" => lock().sound.set(a.on("on"), a.whole("volume").max(0) as u32),
        "close" => lock().close(),
        "pointer" => lock().pointer(a.number("x") as f32, a.number("y") as f32, a.buttons(), a.wheel()),
        "moved" => lock().moved(a.whole("dx"), a.whole("dy"), a.buttons(), a.wheel()),
        "playMacro" => lock().play_macro(a.text("name")),
        "rehome" => lock().rehome(),
        "power" => lock().power(a.text("action")),
        "tune" => lock().tune(a.text("mouse"), a.text("quality")),
        "control" => lock().control(a.on("take")),
        "sendSpecial" => lock().send_special(a.whole("index").max(0) as usize),
        "key" => lock().key(a.text("code"), &a.list("held")),
        "hold" => lock().hold(a.text("code"), a.on("down")),
        "keysUp" => lock().keys_up(),
        "typed" => lock().typed(a.text("text"), &a.list("held")),
        "text" => lock().text(a.text("text")),
        "keyframe" => lock().keyframe(),
        "postponeRestart" => lock().postpone_restart(),
        "adminPageClose" => admin_page::close(),
        _ => return answer(engine, name, &a),
    }
    Some(String::new())
}

fn answer(engine: &Mutex<Engine>, name: &str, a: &Args) -> Option<String> {
    let lock = || engine.lock().unwrap_or_else(|e| e.into_inner());
    Some(match name {
        "boxes" => lock().boxes(),
        "nearby" => lock().nearby(),
        "contact" => Engine::contact(a.text("address")), // network
        "trust" => lock().trust(a.text("address"), a.text("name"), a.text("fingerprint")),
        "signIn" => sign_in(engine, a.text("address"), a.text("user"), a.text("password"), a.text("code")), // network
        "pairCode" => pair_code(engine, a.text("address"), a.text("code")),                                 // network
        "deviceName" => lock().device_name(),
        "pairLink" => lock().pair_link(a.text("text")),
        "isPairLink" => pairing::is_link(a.text("text")).to_string(),
        "newPairing" => lock().new_pairing().to_string(),
        "pair" => engine::pair(engine, a.text("text"), a.text("device"), a.whole("number")), // network
        "edit" => lock().edit(a.text("address"), a.text("name"), a.text("tunnel")),
        "automaticUsesHardware" => AUTOMATIC_USES_HARDWARE.to_string(),
        "open" => lock().open(a.text("address")),
        "record" => lock().record(a.text("name")),
        "stopRecording" => lock().stop_recording(),
        "stream" => lock().stream(),
        "details" => lock().details(),
        "specialKeys" => lock().special_keys(),
        "diagnostics" => lock().diagnostics(),
        // The admin page of the box (D185). Network, but for close.
        "adminPage" | "adminPageRemote" | "adminPageOpen" => {
            let b = lock().saved(a.text("address"));
            match name {
                "adminPage" => admin_page::status(b),
                "adminPageRemote" => admin_page::set_remote(b, a.on("on"), a.text("kind"), a.text("answer")),
                _ => admin_page::open(b, a.text("kind"), a.text("answer")),
            }
        }
        _ => return None,
    })
}

/// The answer when a call failed inside the engine: the screens show it as other errors.
pub fn failed() -> String {
    json!({ "error": "The app had a fault in this step. Try again." }).to_string()
}

#[cfg(test)]
#[path = "calls_tests.rs"]
mod tests;
