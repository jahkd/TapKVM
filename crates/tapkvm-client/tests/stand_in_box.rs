//! A stand-in box for the upgrade test of `scripts/test-distros.sh` (D144):
//! it signs anyone in and offers one file as the client update, so a client
//! of the previous release can be shown to find the update and install it
//! (or, installed by a package manager, to point at apt or dnf).
//!
//!   stand_in_box --serve FILE VERSION
//!     prints `ADDRESS FINGERPRINT` on one line, then answers until standard
//!     input is closed: /api/info, /api/login, /api/client/update (FILE as
//!     VERSION for any platform) and /api/client/download/<platform> (FILE).
//!
//! Run without arguments (as `cargo test` does), it checks itself: it starts a
//! copy of itself and downloads the file the way a client does, over HTTPS
//! pinned to the certificate the copy prints (the client's own TLS code, so the
//! check is the same on Linux, Windows and macOS).

#[path = "../src/tests/fake_server.rs"]
mod fake_server;
#[path = "../src/tls.rs"]
#[allow(dead_code, unused_imports)]
mod tls;

use fake_server::{Reply, Server};
use sha2::Digest;
use std::io::{BufRead, Read, Write};
use std::process::{Command, Stdio};

fn serve(file: &str, version: &str) {
    let body = std::fs::read(file).unwrap_or_else(|e| panic!("{file}: {e}"));
    let (size, sha) = (body.len(), hex::encode(sha2::Sha256::digest(&body)));
    let version = version.to_string();
    let s = Server::start(move |r| {
        let path = r.path.split('?').next().unwrap_or("");
        let signed_in = r.header("authorization") == Some("Bearer stand-in-token");
        match path {
            "/api/info" => Reply::json(200, serde_json::json!({"name": "Stand-in box", "version": version})),
            "/api/login" | "/api/pair" => Reply::json(
                200,
                serde_json::json!({"token": "stand-in-token", "user": "upgrade", "role": "operator", "device_id": 1, "expires": 0}),
            ),
            "/api/client/update" if signed_in => {
                let key = r.path.split("platform=").nth(1).unwrap_or("").split('&').next().unwrap_or("");
                Reply::json(
                    200,
                    serde_json::json!({"available": true, "version": version, "size": size, "sha256": sha,
                                       "url": format!("/api/client/download/{key}")}),
                )
            }
            p if p.starts_with("/api/client/download/") && signed_in => Reply::Http(200, body.clone()),
            _ => Reply::json(404, serde_json::json!({"error": "not here"})),
        }
    });
    println!("{} {}", s.addr, s.fingerprint);
    std::io::stdout().flush().unwrap();
    // Until whoever started it closes standard input.
    let _ = std::io::stdin().read_to_end(&mut Vec::new());
}

fn self_check() {
    let dir = std::env::temp_dir().join(format!("tapkvm-stand-in-box-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("program");
    std::fs::write(&file, b"the new program").unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args(["--serve", file.to_str().unwrap(), "9.9.9"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut line = String::new();
    std::io::BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let mut words = line.split_whitespace();
    let addr = words.next().expect("the address").to_string();
    let fp = words.next().expect("the fingerprint").to_string();
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
    let (cfg, _) = tls::client_config(Some(&fp));
    let client = reqwest::Client::builder().tls_backend_preconfigured((*cfg).clone()).build().unwrap();
    let get = |path: &str| -> Vec<u8> {
        rt.block_on(async {
            let r = client
                .get(format!("https://{addr}{path}"))
                .bearer_auth("stand-in-token")
                .send()
                .await
                .unwrap_or_else(|e| panic!("GET {path}: {e:#}"));
            assert!(r.status().is_success(), "GET {path}: {}", r.status());
            r.bytes().await.unwrap().to_vec()
        })
    };
    let offer: serde_json::Value = serde_json::from_slice(&get("/api/client/update?platform=linux-x86_64&version=1.0.0")).unwrap();
    assert_eq!(offer["version"], "9.9.9");
    assert_eq!(offer["url"], "/api/client/download/linux-x86_64");
    assert_eq!(offer["size"], 15);
    assert_eq!(get("/api/client/download/linux-x86_64"), b"the new program");
    drop(child.stdin.take());
    child.wait().unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    println!("stand-in box: serves the update as a client fetches it");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--serve") if args.len() == 4 => serve(&args[2], &args[3]),
        None => self_check(),
        // cargo test passes its own options (e.g. -q, --test-threads): run the check.
        Some(a) if a.starts_with('-') => self_check(),
        _ => {
            eprintln!("usage: stand_in_box --serve FILE VERSION");
            std::process::exit(2);
        }
    }
}
