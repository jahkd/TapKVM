use super::*;
use crate::testkit::*;

/// A box with no tunnel is always reached on its private address, without a probe.
#[tokio::test]
async fn without_a_tunnel_nothing_changes() {
    let c = cert();
    register("10.255.0.1:443", None, pinned(&c.fp));
    assert_eq!(address("10.255.0.1:443").await, ("10.255.0.1:443".to_string(), Way::Private));
    assert_eq!(address("never-registered.lan:443").await.1, Way::Private);
}

/// The private network first; the tunnel when it does not answer; back to private
/// when it answers again (wait_for_private), then the next connection goes there.
#[tokio::test(flavor = "multi_thread")]
async fn private_first_tunnel_then_back() {
    let c = cert();
    let (url, _) = tunnel_box(&c).await;
    // The box's private address answers: used, and the answer is kept for a while.
    let lan = private_box(&c).await.to_string();
    register_with_url(&lan, &url, &c.fp);
    assert_eq!(address(&lan).await, (lan.clone(), Way::Private));
    // A private address that does not answer: the tunnel, and the box answers through it.
    // The port stays held the whole test (freeing it and binding it again later lets
    // another test take it): connections are dropped until the box "comes back".
    let held = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gone = held.local_addr().unwrap().to_string();
    let open = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let acc = acceptor(&c);
    let is_open = open.clone();
    tokio::spawn(async move {
        while let Ok((s, _)) = held.accept().await {
            if is_open.load(std::sync::atomic::Ordering::SeqCst) {
                tokio::spawn(answer(acc.clone(), s));
            }
        }
    });
    register_with_url(&gone, &url, &c.fp);
    let (a, way) = address(&gone).await;
    assert_eq!(way, Way::Tunnel);
    assert_ne!(a, gone);
    assert_eq!(ask(&a, &c.fp, "via tunnel").await.unwrap(), "box got: via tunnel\n");
    assert_eq!(address(&gone).await, (a.clone(), Way::Tunnel), "the same forwarder while on the tunnel");
    // The box comes back on its private address: wait_for_private returns, private again.
    open.store(true, std::sync::atomic::Ordering::SeqCst);
    tokio::time::timeout(std::time::Duration::from_secs(10), wait_for_private(&gone)).await.expect("moved back within 10 s");
    assert_eq!(current(&gone), Some(Way::Private));
    assert_eq!(address(&gone).await, (gone.clone(), Way::Private));
}

/// Another device answering on the box's private address (another network, same
/// address) is not the box: the tunnel is used, never a certificate warning.
#[tokio::test]
async fn another_device_on_the_private_address_leads_to_the_tunnel() {
    let (c, other) = (cert(), cert());
    let (url, _) = tunnel_box(&c).await;
    let impostor = private_box(&other).await.to_string();
    assert!(!probe(&impostor, pinned(&c.fp)).await);
    register_with_url(&impostor, &url, &c.fp);
    let (a, way) = address(&impostor).await;
    assert_eq!(way, Way::Tunnel);
    assert_eq!(ask(&a, &c.fp, "the real box").await.unwrap(), "box got: the real box\n");
}

/// A ws:// tunnel on this computer stands in for wss://<host> in the tests.
fn register_with_url(private: &str, url: &str, fp: &str) {
    with(|m| {
        m.insert(private.to_string(), Box_ { tunnel: Some(url.to_string()), pinned: pinned(fp), way: None, fwd: None, mismatch: None });
    });
}

/// The tunnel is used only when it reaches the box: a tunnel that does not answer,
/// or one that leads to another certificate, keeps the app on the private address
/// (it retries there; nothing is kept), and a working one is taken.
#[tokio::test(flavor = "multi_thread")]
async fn the_tunnel_is_checked_before_it_is_used() {
    let (c, other) = (cert(), cert());
    let dead = |l: tokio::net::TcpListener| l.local_addr().unwrap().to_string();
    let gone = dead(tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap());
    // A tunnel nothing listens on.
    let nobody = dead(tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap());
    register_with_url(&gone, &format!("ws://{nobody}{}", crate::E2E_PATH), &c.fp);
    assert_eq!(address(&gone).await, (gone.clone(), Way::Private), "a dead tunnel is not used");
    assert_eq!(current(&gone), None, "nothing chosen: the next connection looks again");
    // A tunnel to another box (another certificate).
    let (wrong, _) = tunnel_box(&other).await;
    register_with_url(&gone, &wrong, &c.fp);
    assert_eq!(address(&gone).await, (gone.clone(), Way::Private), "a tunnel to another certificate is not used");
    // The box's own tunnel.
    let (url, _) = tunnel_box(&c).await;
    register_with_url(&gone, &url, &c.fp);
    let (a, way) = address(&gone).await;
    assert_eq!(way, Way::Tunnel);
    assert_eq!(ask(&a, &c.fp, "checked").await.unwrap(), "box got: checked\n");
}

/// 1.1.7 audit: a tunnel that answers with another certificate is not used, and
/// it is told apart from a tunnel that does not answer: the app can then warn
/// about a changed certificate (D41) in place of trying the private address for ever.
#[tokio::test(flavor = "multi_thread")]
async fn a_tunnel_to_another_certificate_is_told_apart_from_no_answer() {
    let (c, other) = (cert(), cert());
    let dead = |l: tokio::net::TcpListener| l.local_addr().unwrap().to_string();
    let gone = dead(tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap());
    let nobody = dead(tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap());
    register_with_url(&gone, &format!("ws://{nobody}{}", crate::E2E_PATH), &c.fp);
    assert_eq!(address(&gone).await.1, Way::Private);
    assert_eq!(tunnel_mismatch(&gone), None, "no answer is not a changed certificate");
    let (wrong, _) = tunnel_box(&other).await;
    register_with_url(&gone, &wrong, &c.fp);
    assert_eq!(address(&gone).await, (gone.clone(), Way::Private), "not used");
    let at = tunnel_mismatch(&gone).expect("a changed certificate through the tunnel");
    // The app connects there with its own pinned settings and sees the other certificate.
    assert!(ask(&at, &c.fp, "x").await.is_err(), "the pin still refuses it");
    assert_eq!(ask(&at, &other.fp, "x").await.unwrap(), "box got: x\n", "it leads to the box that presents the other certificate");
    // The box's own tunnel again: no mismatch.
    let (url, _) = tunnel_box(&c).await;
    register_with_url(&gone, &url, &c.fp);
    assert_eq!(address(&gone).await.1, Way::Tunnel);
    assert_eq!(tunnel_mismatch(&gone), None);
}
