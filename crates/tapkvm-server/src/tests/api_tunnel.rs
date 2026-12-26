//! Remote access settings (D159, api/tunnel.rs) against a fake root helper.

use super::perms::{elevated_admin, user_in, web};
use super::*;
use crate::netctl::NetdResponse;
use axum::http::StatusCode as S;
use serde_json::json;

/// A made-up token in Cloudflare's form (base64 of {"a","t","s"}).
static TOKEN: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD
        .encode(r#"{"a":"0123456789abcdef","t":"5c1a2b3c-0000-4000-8000-1234567890ab","s":"c2VjcmV0"}"#)
});

fn helper(name: &str) -> FakeNetd {
    FakeNetd::start(name, |r| match (r["cmd"].as_str(), r["action"].as_str()) {
        (Some("tunnel"), Some("on")) if r["token"] == *TOKEN => NetdResponse::ok(json!({ "connected": true })),
        (Some("tunnel"), Some("on")) => NetdResponse::err("That is not a tunnel token"),
        (Some("tunnel"), Some("status")) => NetdResponse::ok(json!({ "running": true, "connected": true, "version": "2026.12.2" })),
        (Some("tunnel"), _) => NetdResponse::ok(json!({ "message": "done" })),
        _ => NetdResponse::ok(json!({})),
    })
}

fn audit_of(app: &App, action: &str) -> Vec<(String, String)> {
    app.db.audit_list(0, None, action).unwrap().into_iter().filter(|r| r.action == action).map(|r| (r.target, r.result)).collect()
}

/// The task `id` once it has finished.
async fn ended(app: &App, id: i64) -> crate::db::Notice {
    for _ in 0..200 {
        if let Some(n) = app.db.notice(id).unwrap()
            && n.state != "running"
        {
            return n;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("task {id} did not finish");
}

/// On: the hostname is checked, the token goes to the helper only (not stored by
/// the server, not in the audit trail), and the state follows the helper's answer.
/// Off: the helper stops it and the setting is cleared.
#[tokio::test]
async fn remote_access_is_turned_on_and_off_by_an_elevated_admin() {
    let n = helper("tunnel-api");
    let (app, _rx, dir) = test_app_netd("tunnel-api", &n);
    let on = |host: &str, token: Option<&str>| json!({ "enabled": true, "host": host, "token": token });
    let plain = web(&app, "admin", ADMIN_PW.as_str()).await;
    assert_eq!(plain.post("/api/tunnel", on("kvm.example.com", Some(TOKEN.as_str()))).await.json["code"], "elevation_required");
    let a = elevated_admin(&app).await;
    for bad in ["", "localhost", "http://10.0.0.5:8080", "kvm.example.com/e2e", "kvm.example.com:8443", "https://kvm.example.com/x"] {
        assert_eq!(a.post("/api/tunnel", on(bad, Some(TOKEN.as_str()))).await.status, S::BAD_REQUEST, "{bad:?}");
    }
    let r = a.post("/api/tunnel", on("kvm.example.com", None)).await;
    assert!(r.json["error"].as_str().unwrap().contains("token"), "{}", r.json);
    assert!(n.sent("tunnel").is_empty(), "nothing reaches the helper before both are right");
    // D161: the helper's work is a task; its outcome is the task's.
    let r = a.post("/api/tunnel", on("kvm.example.com", Some("garbage"))).await;
    assert_eq!(r.status, S::ACCEPTED, "{}", r.json);
    let t = ended(&app, r.json["task"].as_i64().unwrap()).await;
    assert_eq!((t.state.as_str(), t.result.as_str()), ("failed", "That is not a tunnel token"));
    assert!(!crate::tunnel::enabled(&app), "the helper refused: still off");
    let r = a.post("/api/tunnel", on(" KVM.Example.com ", Some(TOKEN.as_str()))).await;
    assert_eq!(r.status, S::ACCEPTED, "{}", r.json);
    assert_eq!(ended(&app, r.json["task"].as_i64().unwrap()).await.state, "ok");
    assert!(crate::tunnel::enabled(&app));
    assert_eq!(crate::tunnel::host(&app).as_deref(), Some("kvm.example.com"));
    let g = a.get("/api/tunnel").await;
    assert_eq!(
        (g.json["enabled"].clone(), g.json["host"].clone(), g.json["helper"]["connected"].clone()),
        (json!(true), json!("kvm.example.com"), json!(true))
    );
    // The token: sent to the helper, and nowhere else.
    assert!(n.sent("tunnel").iter().any(|r| r["token"] == *TOKEN));
    let settings = format!("{:?}", app.db.all_settings().unwrap());
    assert!(!settings.contains(TOKEN.as_str()), "the server does not keep the token");
    assert!(
        !format!("{:?}", app.db.audit_list(0, None, "").unwrap().iter().map(|r| (&r.target, &r.result)).collect::<Vec<_>>())
            .contains(TOKEN.as_str())
    );
    assert!(!g.json.to_string().contains(TOKEN.as_str()));
    // A failure says why in the audit trail (1.0.18 said only "failed", so the
    // Pi Zero W's "os error 2" could not be traced from it).
    assert_eq!(
        audit_of(&app, "tunnel.on"),
        [("kvm.example.com".into(), "ok".into()), ("kvm.example.com".into(), "That is not a tunnel token".into())]
    );
    assert_eq!(a.post("/api/tunnel/update", json!({})).await.status, S::OK);
    assert_eq!(a.post("/api/tunnel", json!({ "enabled": false })).await.status, S::OK);
    assert!(!crate::tunnel::enabled(&app) && crate::tunnel::host(&app).is_none());
    assert!(n.sent("tunnel").iter().any(|r| r["action"] == "off"));
    assert_eq!(audit_of(&app, "tunnel.off"), [("".into(), "ok".into())]);
    let _ = std::fs::remove_dir_all(dir);
}

/// Only a security manager changes it: an elevated operator is refused, and nothing reaches the helper.
#[tokio::test]
async fn an_operator_cannot_change_remote_access() {
    let n = helper("tunnel-operator");
    let (app, _rx, dir) = test_app_netd("tunnel-operator", &n);
    let a = elevated_admin(&app).await;
    user_in(&app, &a, "op", &[crate::perm::OPERATOR.id]).await;
    let op = web(&app, "op", "user-password-1").await;
    assert_eq!(op.post("/api/elevate", json!({ "password": "user-password-1" })).await.status, S::OK);
    assert_eq!(
        op.post("/api/tunnel", json!({ "enabled": true, "host": "kvm.example.com", "token": TOKEN.as_str() })).await.status,
        S::FORBIDDEN
    );
    assert_eq!(op.post("/api/tunnel", json!({ "enabled": false })).await.status, S::FORBIDDEN);
    assert_eq!(op.post("/api/tunnel/update", json!({})).await.status, S::FORBIDDEN);
    assert!(n.sent("tunnel").is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

/// D161 hands the running task back for the same request. Another hostname or token is not
/// that request: it is refused while the first one runs, and never dropped without a word.
#[tokio::test]
async fn other_values_are_refused_while_remote_access_is_turned_on() {
    let (end, ended) = std::sync::mpsc::channel::<()>();
    let ended = std::sync::Mutex::new(ended);
    let n = FakeNetd::start("tunnel-other-values", move |r| {
        if (r["cmd"].as_str(), r["action"].as_str()) == (Some("tunnel"), Some("on")) {
            let _ = ended.lock().unwrap().recv_timeout(std::time::Duration::from_secs(60));
        }
        NetdResponse::ok(json!({ "message": "done" }))
    });
    let (app, _rx, dir) = test_app_netd("tunnel-other-values", &n);
    let a = elevated_admin(&app).await;
    let on = |host: &str, token: &str| json!({ "enabled": true, "host": host, "token": token });
    let first = a.post("/api/tunnel", on("wrong.example.com", TOKEN.as_str())).await;
    assert_eq!(first.status, S::ACCEPTED, "{}", first.json);
    let same = a.post("/api/tunnel", on(" Wrong.example.com", TOKEN.as_str())).await;
    assert_eq!((same.status, same.json["task"].clone()), (S::ACCEPTED, first.json["task"].clone()));
    // The page can tell this state from a token that is left over.
    let g = a.get("/api/tunnel").await;
    assert_eq!((g.json["enabled"].clone(), g.json["task"].clone()), (json!(false), first.json["task"].clone()), "{}", g.json);
    for other in [on("kvm.example.com", TOKEN.as_str()), on("wrong.example.com", "another-token")] {
        let r = a.post("/api/tunnel", other).await;
        assert_eq!(r.status, S::CONFLICT, "{}", r.json);
        assert!(r.json["error"].as_str().unwrap().contains("with other values"), "{}", r.json);
        assert!(!r.json.to_string().contains("another-token"));
    }
    end.send(()).unwrap();
    assert_eq!(ended_ok(&app, &first).await, "ok");
    let g = a.get("/api/tunnel").await;
    assert_eq!((g.json["enabled"].clone(), g.json["task"].clone()), (json!(true), serde_json::Value::Null), "{}", g.json);
    // The first request ended: the corrected hostname is taken.
    let r = a.post("/api/tunnel", on("kvm.example.com", TOKEN.as_str())).await;
    assert_eq!(r.status, S::ACCEPTED, "{}", r.json);
    end.send(()).unwrap();
    assert_eq!(ended_ok(&app, &r).await, "ok");
    assert_eq!(crate::tunnel::host(&app).as_deref(), Some("kvm.example.com"));
    let _ = std::fs::remove_dir_all(dir);
}

async fn ended_ok(app: &App, r: &Resp) -> String {
    ended(app, r.json["task"].as_i64().unwrap()).await.state
}
