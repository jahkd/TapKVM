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
    let free = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gone = free.local_addr().unwrap().to_string();
    drop(free);
    register_with_url(&gone, &url, &c.fp);
    let (a, way) = address(&gone).await;
    assert_eq!(way, Way::Tunnel);
    assert_ne!(a, gone);
    assert_eq!(ask(&a, &c.fp, "via tunnel").await.unwrap(), "box got: via tunnel\n");
    assert_eq!(address(&gone).await, (a.clone(), Way::Tunnel), "the same forwarder while on the tunnel");
    // The box comes back on its private address: wait_for_private returns, private again.
    let back = tokio::net::TcpListener::bind(&gone).await.unwrap();
    let acc = acceptor(&c);
    tokio::spawn(async move {
        while let Ok((s, _)) = back.accept().await {
            tokio::spawn(answer(acc.clone(), s));
        }
    });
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
        m.insert(private.to_string(), Box_ { tunnel: Some(url.to_string()), pinned: pinned(fp), way: None, fwd: None });
    });
}
