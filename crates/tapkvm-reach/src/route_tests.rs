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
        m.insert(private.to_string(), Box_::new(Some(url.to_string()), pinned(fp)));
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

/// 1.2.0 audit: a tunnel that answers with another certificate is not used, and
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

// ---------------------------------------------------- a box at another address (D192)

/// Stands in for mDNS: what "the network" says for each certificate, and how often it was asked.
type Claims = HashMap<String, (Vec<String>, usize)>;
static NETWORK: Mutex<Option<Claims>> = Mutex::new(None);

fn network_says(fp: &str, at: &[&str]) {
    let mut n = NETWORK.lock().unwrap();
    n.get_or_insert_with(HashMap::new).insert(fp.to_string(), (at.iter().map(|a| a.to_string()).collect(), 0));
    drop(n);
    set_finder(Arc::new(|fp, _| {
        NETWORK.lock().unwrap().as_mut().and_then(|n| n.get_mut(fp)).map_or(vec![], |e| {
            e.1 += 1;
            e.0.clone()
        })
    }));
}

fn asked(fp: &str) -> usize {
    NETWORK.lock().unwrap().as_ref().and_then(|n| n.get(fp)).map_or(0, |e| e.1)
}

/// An address where nothing answers. The port stays held, so no other test gets it.
fn silent_address() -> (std::net::TcpListener, String) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let a = l.local_addr().unwrap().to_string();
    (l, a)
}

/// The router gave the box another address: it is found by its certificate, and the app is
/// told what to save. No tunnel is necessary.
#[tokio::test(flavor = "multi_thread")]
async fn a_box_at_a_new_address_is_found_by_its_certificate() {
    let c = cert();
    let (_held, old) = silent_address();
    let new = private_box(&c).await.to_string();
    network_says(&c.fp, &[&new]);
    register(&old, None, pinned(&c.fp));
    identify(&old, &c.fp, &[]);
    assert_eq!(address(&old).await, (new.clone(), Way::Private));
    assert_eq!(moved(&old, &c.fp), Some(new.clone()));
    assert_eq!(ask(&new, &c.fp, "hello").await.unwrap(), "box got: hello\n");
    // The next connection goes there directly.
    let n = asked(&c.fp);
    forget(&old);
    assert_eq!(address(&old).await, (new, Way::Private));
    assert_eq!(asked(&c.fp), n, "no second search");
}

/// Anyone on the network can announce the box's certificate. Only a device that has its key
/// completes the handshake: an impostor is never used and never saved.
#[tokio::test(flavor = "multi_thread")]
async fn a_device_that_only_claims_the_certificate_is_not_the_box() {
    let (c, other) = (cert(), cert());
    let (_held, old) = silent_address();
    let impostor = private_box(&other).await.to_string();
    network_says(&c.fp, &[&impostor]);
    register(&old, None, pinned(&c.fp));
    identify(&old, &c.fp, &[]);
    assert_eq!(address(&old).await, (old.clone(), Way::Private));
    assert_eq!(moved(&old, &c.fp), None);
    assert!(asked(&c.fp) > 0, "it looked");
    // With the real box behind the impostor in the list, the real one is taken.
    let real = private_box(&c).await.to_string();
    network_says(&c.fp, &[&impostor, &real]);
    with(|m| m.get_mut(&old).unwrap().missed = None); // as after the pause between two searches
    assert_eq!(address(&old).await, (real.clone(), Way::Private));
    assert_eq!(moved(&old, &c.fp), Some(real));
}

/// A box that answers at its saved address is not searched for.
#[tokio::test(flavor = "multi_thread")]
async fn a_box_at_its_address_causes_no_search() {
    let c = cert();
    let at = private_box(&c).await.to_string();
    network_says(&c.fp, &["127.0.0.1:1"]);
    register(&at, None, pinned(&c.fp));
    identify(&at, &c.fp, &[]);
    assert_eq!(address(&at).await, (at.clone(), Way::Private));
    assert_eq!((asked(&c.fp), moved(&at, &c.fp)), (0, None));
}

/// Over a VPN there is no mDNS: the addresses that the box told the app before are tried.
#[tokio::test(flavor = "multi_thread")]
async fn the_addresses_the_box_told_are_tried_without_a_search() {
    let c = cert();
    let (_held, old) = silent_address();
    let new = private_box(&c).await.to_string();
    network_says(&c.fp, &[]);
    register(&old, None, pinned(&c.fp));
    // A public address and a name are not tried: only addresses of private networks.
    identify(&old, &c.fp, &["203.0.113.5:443".into(), "kvm.example.com:443".into(), new.clone()]);
    assert_eq!(address(&old).await, (new.clone(), Way::Private));
    assert_eq!((asked(&c.fp), moved(&old, &c.fp)), (0, Some(new)));
}

/// A box saved by a name that still leads somewhere is reached at the address found, but the
/// name stays saved: the network can lead it to the box again.
#[tokio::test(flavor = "multi_thread")]
async fn a_name_that_works_is_not_replaced_by_an_address() {
    let c = cert();
    let (_held, old) = silent_address();
    let new = private_box(&c).await.to_string();
    network_says(&c.fp, &[&new]);
    let name = old.replace("127.0.0.1", "localhost");
    register(&name, None, pinned(&c.fp));
    identify(&name, &c.fp, &[]);
    assert_eq!(address(&name).await, (new, Way::Private));
    assert_eq!(moved(&name, &c.fp), None);
}

/// The host name of the box was changed: the old name leads nowhere, so the address where the
/// box answers is saved in its place (D193). A label of 70 letters fails without a DNS question.
#[tokio::test(flavor = "multi_thread")]
async fn a_name_that_is_gone_is_replaced_by_the_address() {
    let c = cert();
    let new = private_box(&c).await.to_string();
    network_says(&c.fp, &[&new]);
    let name = format!("{}.local:443", "a".repeat(70));
    register(&name, None, pinned(&c.fp));
    identify(&name, &c.fp, &[]);
    assert_eq!(address(&name).await, (new.clone(), Way::Private));
    assert_eq!(moved(&name, &c.fp), Some(new));
}

/// A box saved at a public address (a port forward) is used at its private one at home, but
/// the public address stays saved: away from home it is the only one that works.
#[test]
fn a_public_address_is_not_replaced_by_a_private_one() {
    let c = cert();
    let public = "203.0.113.9:443";
    register(public, None, pinned(&c.fp));
    identify(public, &c.fp, &[]);
    set_moved(public, &c.fp, Some("192.168.1.20:443".into()), false);
    assert_eq!(moved(public, &c.fp), None);
}

/// The box moves from A to B and back to A, and the app saves each move: the old result for A
/// must not send it to B again, or the two would replace each other for ever.
#[tokio::test(flavor = "multi_thread")]
async fn a_box_that_returns_to_an_earlier_address_settles_there() {
    let c = cert();
    let (_held, b) = silent_address();
    let a = private_box(&c).await.to_string();
    network_says(&c.fp, &[&a]);
    register(&a, None, pinned(&c.fp));
    identify(&a, &c.fp, &[]);
    // Earlier in this run it was found at B and saved there.
    set_moved(&a, &c.fp, Some(b.clone()), false);
    register(&b, None, pinned(&c.fp));
    identify(&b, &c.fp, &[]);
    assert_eq!(address(&b).await, (a.clone(), Way::Private));
    assert_eq!(moved(&b, &c.fp), Some(a.clone()), "saved at A again");
    assert_eq!(moved(&a, &c.fp), None, "and it stays there");
}

/// The certificate of the entry was replaced during a search for the old one: what the search
/// found belongs to the old box.
#[test]
fn a_search_for_the_old_certificate_changes_nothing_for_the_new_one() {
    let (c, other) = (cert(), cert());
    let (_held, at) = silent_address();
    register(&at, None, pinned(&other.fp));
    identify(&at, &other.fp, &[]);
    set_moved(&at, &c.fp, Some("192.168.1.20:443".into()), false);
    assert_eq!(moved(&at, &other.fp), None);
}

/// One device announces the certificate with many addresses: the real box is still tried.
#[tokio::test(flavor = "multi_thread")]
async fn many_false_claims_do_not_hide_the_box() {
    let c = cert();
    let (_held, old) = silent_address();
    let false_ones: Vec<_> = (0..20).map(|_| silent_address()).collect();
    let new = private_box(&c).await.to_string();
    let mut claims: Vec<&str> = false_ones.iter().map(|f| f.1.as_str()).collect();
    claims.push(&new);
    network_says(&c.fp, &claims);
    register(&old, None, pinned(&c.fp));
    identify(&old, &c.fp, &[]);
    assert_eq!(address(&old).await.0, new);
}

/// Only false claims came at first: the search listens again for its full time.
#[tokio::test(flavor = "multi_thread")]
async fn a_false_first_claim_leads_to_a_longer_search() {
    let c = cert();
    let ((_h1, old), (_h2, wrong)) = (silent_address(), silent_address());
    let new = private_box(&c).await.to_string();
    let (fp, late) = (c.fp.clone(), vec![wrong.clone(), new.clone()]);
    register(&old, None, pinned(&c.fp));
    identify(&old, &c.fp, &[]);
    let f: Finder = Arc::new(move |_, full| if full { late.clone() } else { vec![wrong.clone()] });
    assert_eq!(search_network(&old, &fp, &[&old], &pinned(&c.fp), f).await, Some(new));
}

/// A device on the network must not make the app connect to programs on its own computer.
#[test]
fn a_claim_never_leads_to_this_computer() {
    let ask =
        |saved: &str| claims_for(saved, &["127.0.0.1:22".into(), "[::1]:22".into(), "192.168.1.5:443".into(), "203.0.113.5:443".into()]);
    assert_eq!(ask("192.168.1.20:443"), ["192.168.1.5:443"]);
    assert_eq!(ask("127.0.0.1:8443"), ["127.0.0.1:22", "[::1]:22", "192.168.1.5:443"], "a box on this computer");
}

/// A box that is off: requests at the same time cause one search, and the next ones do not
/// wait for a new search each time.
#[tokio::test(flavor = "multi_thread")]
async fn a_box_that_is_off_is_not_searched_for_again_and_again() {
    let c = cert();
    let (_held, old) = silent_address();
    network_says(&c.fp, &[]);
    register(&old, None, pinned(&c.fp));
    identify(&old, &c.fp, &[]);
    let asks: Vec<_> = (0..6)
        .map(|_| {
            tokio::spawn({
                let old = old.clone();
                async move { address(&old).await }
            })
        })
        .collect();
    for a in asks {
        assert_eq!(a.await.unwrap(), (old.clone(), Way::Private));
    }
    let n = asked(&c.fp);
    assert!((1..=2).contains(&n), "{n} searches");
    forget(&old);
    let t = Instant::now();
    address(&old).await;
    assert!(asked(&c.fp) == n && t.elapsed() < PROBE_TIMEOUT + Duration::from_millis(500), "{:?}", t.elapsed());
}

/// The old address drops packets: a box at its new address is used without a wait for it.
#[tokio::test(flavor = "multi_thread")]
async fn the_dead_old_address_does_not_slow_the_new_one() {
    let c = cert();
    let (_held, old) = silent_address();
    let new = private_box(&c).await.to_string();
    register(&old, None, pinned(&c.fp));
    identify(&old, &c.fp, &[]);
    set_moved(&old, &c.fp, Some(new.clone()), false);
    let t = Instant::now();
    assert_eq!(address(&old).await.0, new);
    assert!(t.elapsed() < Duration::from_millis(1500), "{:?}", t.elapsed());
}

/// At home with remote access on, the box at its new address wins over the internet.
#[tokio::test(flavor = "multi_thread")]
async fn a_moved_box_is_used_before_its_tunnel() {
    let c = cert();
    let (_held, old) = silent_address();
    let (url, _) = tunnel_box(&c).await;
    let new = private_box(&c).await.to_string();
    network_says(&c.fp, &[&new]);
    register_with_url(&old, &url, &c.fp);
    identify(&old, &c.fp, &[]);
    assert_eq!(address(&old).await, (new, Way::Private));
}

/// On the tunnel, and the box appears on this network at another address: the app moves there.
#[tokio::test(flavor = "multi_thread")]
async fn an_app_on_the_tunnel_moves_to_the_new_address() {
    let c = cert();
    let (_held, old) = silent_address();
    let (url, _) = tunnel_box(&c).await;
    network_says(&c.fp, &[]);
    register_with_url(&old, &url, &c.fp);
    identify(&old, &c.fp, &[]);
    assert_eq!(address(&old).await.1, Way::Tunnel);
    let new = private_box(&c).await.to_string();
    network_says(&c.fp, &[&new]);
    tokio::time::timeout(Duration::from_secs(20), wait_for_private(&old)).await.expect("moved within 20 s");
    assert_eq!(address(&old).await, (new.clone(), Way::Private));
    assert_eq!(moved(&old, &c.fp), Some(new));
}

/// The box goes back to its saved address: that one is used, and nothing is left to save.
#[tokio::test(flavor = "multi_thread")]
async fn a_box_back_at_its_saved_address_is_not_moved() {
    let c = cert();
    let home = private_box(&c).await.to_string();
    let (_held, elsewhere) = silent_address();
    network_says(&c.fp, &[]);
    register(&home, None, pinned(&c.fp));
    identify(&home, &c.fp, &[]);
    with(|m| m.get_mut(&home).unwrap().moved = Some(elsewhere));
    assert_eq!(address(&home).await, (home.clone(), Way::Private));
    assert_eq!(moved(&home, &c.fp), None);
}

/// Another box saved at the old address does not get the address of the first one, and a
/// tunnel that the app learned meanwhile does not lose the new address.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_address_belongs_to_one_certificate() {
    let (c, other) = (cert(), cert());
    let (_held, old) = silent_address();
    let new = private_box(&c).await.to_string();
    network_says(&c.fp, &[&new]);
    register(&old, None, pinned(&c.fp));
    identify(&old, &c.fp, &[]);
    address(&old).await;
    register(&old, Some("kvm.example.com"), pinned(&c.fp));
    assert_eq!(moved(&old, &c.fp), Some(new));
    assert_eq!(moved(&old, &other.fp), None);
    register(&old, None, pinned(&other.fp));
    identify(&old, &other.fp, &[]);
    assert_eq!((moved(&old, &other.fp), moved(&old, &c.fp)), (None, None));
}
