//! The app's end of the tunnel: a port on 127.0.0.1 (a random one) where each
//! connection becomes one WebSocket to `wss://<tunnel host>/e2e`. The app talks
//! HTTPS and its stream WebSocket to that port exactly as to the box on the
//! private network, with the box's certificate pinned; Cloudflare carries the
//! bytes and can't read them.

use crate::pipe::pipe;
use futures_util::{SinkExt, StreamExt};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

/// Connections through one forwarder at once (an app uses two or three).
pub const MAX_CONNECTIONS: usize = 16;

/// The pause after a failed accept (out of file handles), so the loop never spins.
const ACCEPT_RETRY: Duration = Duration::from_millis(100);

/// A running forwarder; it stops when dropped.
pub struct Forwarder {
    addr: SocketAddr,
    url: String,
    task: tokio::task::AbortHandle,
}

impl Drop for Forwarder {
    fn drop(&mut self) {
        self.task.abort();
    }
}

pub use crate::tunnel_url;

/// The outer TLS: Cloudflare's certificate checked against Mozilla's roots.
fn outer_tls() -> Arc<rustls::ClientConfig> {
    let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("ring supports TLS 1.2 and 1.3")
        .with_root_certificates(roots)
        .with_no_client_auth();
    cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
    Arc::new(cfg)
}

/// The runtime every forwarder runs on: one thread for the program's life.
pub(crate) fn runtime() -> &'static tokio::runtime::Handle {
    static RT: std::sync::OnceLock<tokio::runtime::Handle> = std::sync::OnceLock::new();
    RT.get_or_init(|| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("tapkvm-reach-forward".into())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().expect("a tokio runtime");
                let _ = tx.send(rt.handle().clone());
                rt.block_on(std::future::pending::<()>());
            })
            .expect("the forwarders' thread");
        rx.recv().expect("the forwarders' runtime")
    })
}

impl Forwarder {
    /// Start one for `url` (`wss://…`; `ws://` only to this computer, for tests).
    pub async fn start(url: &str) -> std::io::Result<Forwarder> {
        let plain_ok = url.strip_prefix("ws://").is_some_and(|r| r.starts_with("127.0.0.1:") || r.starts_with("[::1]:"));
        if !url.starts_with("wss://") && !plain_ok {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a tunnel address"));
        }
        let std_listener = std::net::TcpListener::bind("127.0.0.1:0")?;
        std_listener.set_nonblocking(true)?;
        let addr = std_listener.local_addr()?;
        let tls = outer_tls();
        let limit = Arc::new(tokio::sync::Semaphore::new(MAX_CONNECTIONS));
        let u = url.to_string();
        // On the forwarders' own runtime, not the caller's: a caller's runtime may be
        // short-lived (the phone's list check) while the stream uses the forwarder later.
        let task = runtime()
            .spawn(async move {
                let Ok(listener) = TcpListener::from_std(std_listener) else { return };
                loop {
                    let tcp = match listener.accept().await {
                        Ok((tcp, _)) => tcp,
                        Err(e) => {
                            // Out of file handles (EMFILE) and the like: the next
                            // accept fails at once too. A pause, never a busy loop.
                            log::debug!("tapkvm-reach: accept failed ({:?})", e.kind());
                            tokio::time::sleep(ACCEPT_RETRY).await;
                            continue;
                        }
                    };
                    let Ok(permit) = limit.clone().try_acquire_owned() else {
                        drop(tcp); // too many at once: refused, as a full server would
                        continue;
                    };
                    let (u, tls) = (u.clone(), tls.clone());
                    tokio::spawn(async move {
                        let _permit = permit;
                        let _ = tcp.set_nodelay(true);
                        if let Err(e) = carry(tcp, &u, tls).await {
                            // The detail can name the tunnel's host: debug only.
                            log::info!("tapkvm-reach: a tunnel connection ended with an error");
                            log::debug!("tapkvm-reach: tunnel connection ended: {e}");
                        }
                    });
                }
            })
            .abort_handle();
        Ok(Forwarder { addr, url: url.to_string(), task })
    }

    /// `127.0.0.1:port`: give this to the app's code in place of the box's address.
    pub fn addr(&self) -> SocketAddr {
        self.addr
    }

    pub fn url(&self) -> &str {
        &self.url
    }
}

/// One local connection through one WebSocket.
async fn carry(mut tcp: tokio::net::TcpStream, url: &str, tls: Arc<rustls::ClientConfig>) -> Result<(), String> {
    let connector = url.starts_with("wss://").then_some(tokio_tungstenite::Connector::Rustls(tls));
    let fut = tokio_tungstenite::connect_async_tls_with_config(url, None, true, connector);
    let (ws, _) = tokio::time::timeout(Duration::from_secs(10), fut)
        .await
        .map_err(|_| "the tunnel did not answer in 10 s".to_string())?
        .map_err(|e| e.to_string())?;
    let (sink, stream) = ws.split();
    let rx = stream.map(|m| match m {
        Ok(Message::Binary(b)) => Ok(Some(b.to_vec())),
        Ok(Message::Close(_)) => Err(()),
        Ok(_) => Ok(None),
        Err(_) => Err(()),
    });
    let tx = sink.with(|b: Vec<u8>| async move { Ok::<_, tokio_tungstenite::tungstenite::Error>(Message::Binary(b.into())) });
    let mut far = pipe(rx, Box::pin(tx));
    tokio::io::copy_bidirectional(&mut tcp, &mut far).await.map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
#[path = "forward_tests.rs"]
mod tests;
