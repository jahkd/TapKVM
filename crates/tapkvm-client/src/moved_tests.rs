//! A box that moves, on a real network (D192). Its own file: the test client and the Android
//! engine include `net.rs` or `discover.rs`, not both.

use crate::config::ServerEntry;
use crate::discover::find;
use crate::net::StreamEvent;
use crate::net::server_tests::run;
use std::sync::Arc;
use std::time::Duration;
use tapkvm_proto::Control;

/// On a real network with a real box: `tests/e2e/moved-box.sh` runs it and moves the box.
/// `TAPKVM_TEST_MODE`: `watch` = a running stream goes on at the new address (it prints a
/// line when it plays), `fresh` = the app starts later and knows only the old address.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the containers of tests/e2e/moved-box.sh"]
async fn a_moved_box_on_a_real_network() {
    // The coverage run takes ignored tests too. The script needs the FOUND line, so a skip is no pass there.
    if std::env::var_os("TAPKVM_TEST_MODE").is_none() {
        return eprintln!("skipped: tests/e2e/moved-box.sh runs this test");
    }
    let env = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("{k} is not set"));
    tapkvm_reach::route::set_finder(Arc::new(|fp, full| find(fp, full).unwrap_or_default()));
    let saved = crate::config::ClientConfig::load().unwrap().find(None).unwrap().clone();
    let e = ServerEntry { also: vec![], ..saved };
    let (old, fp, new) = (e.host_port(), e.fingerprint.clone(), env("TAPKVM_TEST_NEW"));
    let mut r = run(e);
    let playing = |e: &StreamEvent| matches!(e, StreamEvent::Connected { tunnel: false, .. });
    if env("TAPKVM_TEST_MODE") == "watch" {
        r.until("the box at its first address", playing).await;
        assert_eq!(tapkvm_reach::route::moved(&old, &fp), None);
        eprintln!("PLAYING");
        for _ in 0..8 {
            if let Ok(ev) = tokio::time::timeout(Duration::from_secs(10), r.ev.recv()).await
                && matches!(ev, Some(StreamEvent::Disconnected { .. }))
            {
                break;
            }
        }
    }
    let start = std::time::Instant::now();
    while tapkvm_reach::route::moved(&old, &fp).as_deref() != Some(&new) {
        assert!(start.elapsed() < Duration::from_secs(90), "not found: {:?}", tapkvm_reach::route::moved(&old, &fp));
        let _ = tokio::time::timeout(Duration::from_millis(200), r.ev.recv()).await;
    }
    r.until("the picture from the new address", |e| matches!(e, StreamEvent::Control(Control::Status { .. }))).await;
    eprintln!("FOUND after {:.1} s", start.elapsed().as_secs_f32());
}
