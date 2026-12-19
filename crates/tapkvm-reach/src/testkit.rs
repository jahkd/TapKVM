//! For the tests: a box (TLS with a self-signed certificate, answering one line),
//! a stand-in for Cloudflare (a WebSocket relay that records what it carries),
//! and TLS settings pinned to a certificate.

use crate::pipe::pipe;
use futures_util::{SinkExt, StreamExt};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use sha2::Digest;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message;

pub struct Cert {
    pub der: CertificateDer<'static>,
    pub key: Vec<u8>,
    pub fp: String,
}

pub fn cert() -> Cert {
    let c = rcgen::generate_simple_self_signed(vec!["tapkvm.local".into()]).unwrap();
    let der = c.cert.der().clone();
    let fp = hex(&sha2::Sha256::digest(&der));
    Cert { der, key: c.signing_key.serialize_der(), fp }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

pub fn acceptor(c: &Cert) -> tokio_rustls::TlsAcceptor {
    let cfg = rustls::ServerConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![c.der.clone()], PrivateKeyDer::Pkcs8(c.key.clone().into()))
        .unwrap();
    tokio_rustls::TlsAcceptor::from(Arc::new(cfg))
}

/// Accepts only the certificate with this SHA-256, whatever name it carries (as the apps pin).
#[derive(Debug)]
struct Pin(String);

impl rustls::client::danger::ServerCertVerifier for Pin {
    fn verify_server_cert(
        &self,
        end: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        if hex(&sha2::Sha256::digest(end)) == self.0 {
            Ok(rustls::client::danger::ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("certificate changed".into()))
        }
    }
    fn verify_tls12_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(m, c, d, &provider().signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        m: &[u8],
        c: &CertificateDer<'_>,
        d: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(m, c, d, &provider().signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        provider().signature_verification_algorithms.supported_schemes()
    }
}

pub fn pinned(fp: &str) -> Arc<rustls::ClientConfig> {
    let cfg = rustls::ClientConfig::builder_with_provider(provider())
        .with_safe_default_protocol_versions()
        .unwrap()
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(Pin(fp.to_string())))
        .with_no_client_auth();
    Arc::new(cfg)
}

/// Serve TLS connections on a stream: read one line, answer `box got: <line>`.
pub async fn answer<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(acc: tokio_rustls::TlsAcceptor, s: S) {
    let Ok(tls) = acc.accept(s).await else { return };
    let mut r = BufReader::new(tls);
    let mut line = String::new();
    if r.read_line(&mut line).await.is_ok() {
        let _ = r.get_mut().write_all(format!("box got: {line}").as_bytes()).await;
        let _ = r.get_mut().shutdown().await;
    }
}

/// The box on a private address: 127.0.0.1:port, TLS directly.
pub async fn private_box(c: &Cert) -> std::net::SocketAddr {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let a = l.local_addr().unwrap();
    let acc = acceptor(c);
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            tokio::spawn(answer(acc.clone(), s));
        }
    });
    a
}

/// The tunnel: a WebSocket relay (where Cloudflare would be) in front of the box's
/// TLS. Returns its `ws://` URL and everything it carried, both ways.
pub async fn tunnel_box(c: &Cert) -> (String, Arc<Mutex<Vec<u8>>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("ws://{}{}", l.local_addr().unwrap(), crate::E2E_PATH);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let acc = acceptor(c);
    let s2 = seen.clone();
    tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            let (acc, seen) = (acc.clone(), s2.clone());
            tokio::spawn(async move {
                let Ok(ws) = tokio_tungstenite::accept_async(s).await else { return };
                let (sink, stream) = ws.split();
                let seen_in = seen.clone();
                let rx = stream.map(move |m| match m {
                    Ok(Message::Binary(b)) => {
                        seen_in.lock().unwrap().extend_from_slice(&b);
                        Ok(Some(b.to_vec()))
                    }
                    Ok(Message::Close(_)) | Err(_) => Err(()),
                    Ok(_) => Ok(None),
                });
                let tx = sink.with(move |b: Vec<u8>| {
                    seen.lock().unwrap().extend_from_slice(&b);
                    async move { Ok::<_, tokio_tungstenite::tungstenite::Error>(Message::Binary(b.into())) }
                });
                answer(acc, pipe(rx, Box::pin(tx))).await;
            });
        }
    });
    (url, seen)
}

/// Through TLS pinned to `fp` at `addr`: send a line, return the answer.
pub async fn ask(addr: &str, fp: &str, line: &str) -> Result<String, String> {
    use tokio::io::AsyncReadExt;
    let tcp = tokio::net::TcpStream::connect(addr).await.map_err(|e| e.to_string())?;
    let name = ServerName::try_from("tapkvm.local").unwrap();
    let mut tls = tokio_rustls::TlsConnector::from(pinned(fp)).connect(name, tcp).await.map_err(|e| e.to_string())?;
    tls.write_all(format!("{line}\n").as_bytes()).await.map_err(|e| e.to_string())?;
    let mut out = String::new();
    tls.read_to_string(&mut out).await.map_err(|e| e.to_string())?;
    Ok(out)
}
