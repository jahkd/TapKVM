use super::*;
use crate::testkit::*;

/// Through the forwarder and the relay, the app's TLS ends on the box, pinned; the
/// relay (Cloudflare's place) carries only ciphertext: neither the request, the
/// answer nor the token appears in what it saw.
#[tokio::test]
async fn the_relay_sees_only_ciphertext() {
    let c = cert();
    let (url, seen) = tunnel_box(&c).await;
    let f = Forwarder::start(&url).await.unwrap();
    assert!(f.addr().ip().is_loopback());
    let secret = "GET /api/stream token=tk_0123456789abcdef";
    let got = ask(&f.addr().to_string(), &c.fp, secret).await.unwrap();
    assert_eq!(got, format!("box got: {secret}\n"));
    let seen = seen.lock().unwrap().clone();
    assert!(seen.len() > 200, "the handshake and the data went through the relay ({} bytes)", seen.len());
    for plain in [secret.as_bytes(), b"tk_0123456789abcdef", b"box got", b"/api/stream"] {
        assert!(!seen.windows(plain.len()).any(|w| w == plain), "{:?} readable at the relay", String::from_utf8_lossy(plain));
    }
}

/// Another certificate behind the tunnel (Cloudflare or anyone in between answering
/// itself) fails the pin, exactly as on the private network.
#[tokio::test]
async fn a_box_with_another_certificate_fails_the_pin() {
    let (c, other) = (cert(), cert());
    let (url, _) = tunnel_box(&other).await;
    let f = Forwarder::start(&url).await.unwrap();
    let e = ask(&f.addr().to_string(), &c.fp, "hello").await.unwrap_err();
    assert!(e.contains("certificate changed"), "{e}");
}

/// Only wss:// (and ws:// to this computer, for tests); hostnames as the admin page shows them.
#[tokio::test]
async fn only_tunnel_addresses_are_taken() {
    for bad in ["http://kvm.example.com/e2e", "ws://kvm.example.com/e2e", "ws://192.168.1.5:80/e2e", "kvm.example.com"] {
        assert!(Forwarder::start(bad).await.is_err(), "{bad}");
    }
    for (host, want) in [
        ("kvm.example.com", Some("wss://kvm.example.com/e2e")),
        ("https://KVM.Example.com/", Some("wss://kvm.example.com/e2e")),
        (" kvm.example.com/e2e ", Some("wss://kvm.example.com/e2e")),
        ("localhost", None),
        ("kvm.example.com:8443", None),
        ("-bad.example.com", None),
        ("kvm..example.com", None),
        ("", None),
        ("user@kvm.example.com", None),
    ] {
        assert_eq!(tunnel_url(host).as_deref(), want, "{host:?}");
    }
}

/// More connections than MAX_CONNECTIONS at once: the extra ones are refused, the rest work.
#[tokio::test]
async fn connections_are_limited() {
    let c = cert();
    let (url, _) = tunnel_box(&c).await;
    let f = Forwarder::start(&url).await.unwrap();
    let mut held = Vec::new();
    for _ in 0..MAX_CONNECTIONS {
        held.push(tokio::net::TcpStream::connect(f.addr()).await.unwrap());
    }
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert!(ask(&f.addr().to_string(), &c.fp, "one too many").await.is_err());
    drop(held);
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    assert_eq!(ask(&f.addr().to_string(), &c.fp, "again").await.unwrap(), "box got: again\n");
}

/// A forwarder outlives the runtime that started it: the phone's list check starts
/// one from a short-lived runtime and the stream, on another, uses it afterwards
/// (it hung with "connect timed out" when the forwarder's tasks lived on the
/// caller's runtime).
#[tokio::test]
async fn a_forwarder_outlives_the_runtime_that_started_it() {
    let c = cert();
    let (url, _) = tunnel_box(&c).await;
    let f = std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let f = rt.block_on(Forwarder::start(&url)).unwrap();
        drop(rt);
        f
    })
    .join()
    .unwrap();
    let got = tokio::time::timeout(std::time::Duration::from_secs(10), ask(&f.addr().to_string(), &c.fp, "after"))
        .await
        .expect("the forwarder still answers")
        .unwrap();
    assert_eq!(got, "box got: after\n");
}
