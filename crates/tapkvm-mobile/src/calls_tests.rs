use super::*;
use crate::engine::no_sink;
use crate::store::TestSealer;

fn engine() -> Mutex<Engine> {
    Mutex::new(Engine::new(None, Box::new(TestSealer), no_sink()))
}

fn ask(e: &Mutex<Engine>, name: &str, args: Value) -> String {
    call(e, name, &args.to_string()).unwrap_or_else(|| panic!("no call {name}"))
}

/// Every function of the Kotlin `EngineApi` has a call with its name, but for what an app does
/// in its own language: so the screens of the two apps can do the same.
#[test]
fn each_function_of_the_android_app_has_a_call() {
    let kt =
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../../android/app/src/main/kotlin/org/tapkvm/android/Engine.kt"))
            .unwrap();
    let api = kt.split("interface EngineApi {").nth(1).unwrap().split("\n}").next().unwrap();
    let names: Vec<&str> = api.lines().filter_map(|l| l.strip_prefix("    fun ")).map(|l| l.split('(').next().unwrap()).collect();
    assert!(names.len() > 35, "{names:?}");
    // The surface, the camera and the APK are Android's own.
    let own = ["surface", "scanFrame", "scanPicture", "updateFind", "updateDownload"];
    let source = include_str!("calls.rs");
    let without: Vec<_> = names.iter().filter(|n| !own.contains(n) && !source.contains(&format!("\"{n}\""))).collect();
    assert!(without.is_empty(), "no call for {without:?}");
}

#[test]
fn a_box_is_added_renamed_and_removed() {
    let e = engine();
    let list = |e: &Mutex<Engine>| -> Value { serde_json::from_str(&ask(e, "boxes", json!({}))).unwrap() };
    assert_eq!(ask(&e, "trust", json!({ "address": "192.0.2.5", "name": "Rack", "fingerprint": "ab".repeat(32) })), "");
    assert_eq!(list(&e)[0]["name"], "Rack");
    assert_eq!(ask(&e, "edit", json!({ "address": "192.0.2.5", "name": "Office" })), "");
    assert_eq!(list(&e)[0]["name"], "Office");
    ask(&e, "remove", json!({ "address": "192.0.2.5" }));
    assert_eq!(list(&e), json!([]));
    let r = ask(&e, "signIn", json!({ "address": "192.0.2.5", "user": "a", "password": "b" }));
    assert_eq!(r, "This box is not on the list.");
}

/// A mistake of a screen is no fault of the app: unknown names, no JSON, arguments of another kind.
#[test]
fn wrong_calls_do_nothing() {
    let e = engine();
    assert_eq!(call(&e, "format the disk", "{}"), None);
    for args in ["", "no json", "[]", "7", r#"{"on":3,"address":[],"x":"a","buttons":1e99,"wheel":-1e99,"held":[1]}"#] {
        for name in ["boxes", "watch", "remove", "pointer", "moved", "key", "sound", "stream", "sendSpecial", "tune"] {
            assert!(call(&e, name, args).is_some(), "{name} {args}");
        }
    }
    ask(&e, "watch", json!({ "on": false }));
}
