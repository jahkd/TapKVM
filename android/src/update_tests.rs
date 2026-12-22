//! The app's own update (D171): which release file is taken, and the check of the
//! signed checksum list. No network here.

use super::*;
use serde_json::json;

const REPO: &str = "jahkd/TapKVM";

fn release(tag: &str, names: &[&str], repo: &str) -> serde_json::Value {
    let assets: Vec<_> = names
        .iter()
        .map(|n| json!({"name": n, "browser_download_url": format!("https://github.com/{repo}/releases/download/{tag}/{n}"), "size": 100}))
        .collect();
    json!({"tag_name": tag, "assets": assets})
}

const LISTS: [&str; 2] = ["SHA256SUMS-desktop", "SHA256SUMS-desktop.sig"];

#[test]
fn a_newer_release_offers_the_apk_of_this_build() {
    let r = release("v1.1.8", &["tapkvm-android-1.1.8.apk", "tapkvm-android-dev-1.1.8.apk", LISTS[0], LISTS[1]], REPO);
    let o = pick(&r, REPO, "1.1.7", false).unwrap();
    assert_eq!((o.version.as_str(), o.asset.as_str()), ("1.1.8", "tapkvm-android-1.1.8.apk"));
    assert_eq!(o.url(), "https://github.com/jahkd/TapKVM/releases/download/v1.1.8/tapkvm-android-1.1.8.apk");
    // The dev build takes the dev app (another application id).
    assert_eq!(pick(&r, REPO, "1.1.7", true).unwrap().asset, "tapkvm-android-dev-1.1.8.apk");
}

#[test]
fn nothing_is_offered_that_is_not_newer_signed_and_from_this_repository() {
    let all = ["tapkvm-android-1.1.8.apk", LISTS[0], LISTS[1]];
    assert!(pick(&release("v1.1.7", &["tapkvm-android-1.1.7.apk", LISTS[0], LISTS[1]], REPO), REPO, "1.1.7", false).is_none(), "the same");
    assert!(pick(&release("v1.1.6", &["tapkvm-android-1.1.6.apk", LISTS[0], LISTS[1]], REPO), REPO, "1.1.7", false).is_none(), "older");
    assert!(pick(&release("v1.1.8", &all[..1], REPO), REPO, "1.1.7", false).is_none(), "no signed list");
    assert!(pick(&release("v1.1.8", &all, "someone/else"), REPO, "1.1.7", false).is_none(), "files of another repository");
    assert!(
        pick(&release("v1.1.8-rc.1", &["tapkvm-android-1.1.8-rc.1.apk", LISTS[0], LISTS[1]], REPO), REPO, "1.1.7", false).is_none(),
        "a pre-release"
    );
    assert!(pick(&release("v1.1.8", &[LISTS[0], LISTS[1]], REPO), REPO, "1.1.7", false).is_none(), "no app in it");
    assert!(pick(&json!({"message": "Not Found"}), REPO, "1.1.7", false).is_none());
}

/// D179: the clients' own releases have the tag `client-v<version>`; a server
/// release is nothing for the app, a joint one still is.
#[test]
fn a_client_release_is_offered_and_a_server_release_is_not() {
    let of =
        |tag: &str, v: &str| pick(&release(tag, &[&format!("tapkvm-android-{v}.apk"), LISTS[0], LISTS[1]], REPO), REPO, "1.2.0", false);
    let o = of("client-v1.4.0", "1.4.0").expect("an offer");
    assert_eq!((o.version.as_str(), o.tag.as_str()), ("1.4.0", "client-v1.4.0"));
    assert_eq!(o.url(), "https://github.com/jahkd/TapKVM/releases/download/client-v1.4.0/tapkvm-android-1.4.0.apk");
    assert_eq!(of("server-v1.9.0", "1.9.0"), None);
    assert_eq!(of("v1.3.0", "1.3.0").expect("a joint release").version, "1.3.0");
}

/// GitHub's request limit is a failed check, never "up to date".
#[test]
fn a_missing_release_is_not_a_failed_request() {
    assert_eq!(found(200), Ok(true));
    assert_eq!(found(404), Ok(false));
    for bad in [403, 429, 500] {
        assert!(found(bad).is_err(), "{bad}");
    }
}

#[test]
fn versions_compare_as_numbers() {
    assert!(newer("1.1.10", "1.1.9"));
    assert!(newer("2.0.0", "1.9.9"));
    assert!(!newer("1.1.7", "1.1.7"));
    assert!(!newer("1.1.7", "1.1.8"));
    assert!(!newer("x", "1.1.7"));
}

#[test]
fn the_app_is_used_only_when_the_signed_list_names_exactly_it() {
    let key = tapkvm_pkg::Key::from_pkcs8(&tapkvm_pkg::Key::generate().unwrap()).unwrap();
    let apk = b"PK fake apk".to_vec();
    let sums = format!("{}  tapkvm-android-1.1.8.apk\n", hex::encode(<sha2::Sha256 as sha2::Digest>::digest(&apk)));
    let sig = hex::encode(key.sign(sums.as_bytes()));
    let trusted = vec![key.public().to_vec()];
    assert_eq!(check(sums.as_bytes(), &sig, "tapkvm-android-1.1.8.apk", &apk, &trusted), Ok(()));
    assert!(check(sums.as_bytes(), &sig, "tapkvm-android-1.1.8.apk", b"PK changed", &trusted).is_err(), "changed bytes");
    assert!(check(sums.as_bytes(), &sig, "tapkvm-android-dev-1.1.8.apk", &apk, &trusted).is_err(), "another file");
    let other = tapkvm_pkg::Key::from_pkcs8(&tapkvm_pkg::Key::generate().unwrap()).unwrap();
    assert!(check(sums.as_bytes(), &sig, "tapkvm-android-1.1.8.apk", &apk, &[other.public().to_vec()]).is_err(), "another key");
    assert!(check(sums.as_bytes(), &sig, "tapkvm-android-1.1.8.apk", &apk, &[]).is_err(), "no key built in");
}

#[test]
fn this_build_has_a_release_key_and_a_repository() {
    assert!(!trusted().is_empty(), "deploy/update-keys is built in");
    assert_eq!(BUILT_IN_REPO, "jahkd/TapKVM");
}
