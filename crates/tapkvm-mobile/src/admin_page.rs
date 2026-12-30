//! The box's admin page in the app (D185): the calls to the box and the local proxy
//! are in [`tapkvm_reach::page`]. Here: JSON for the Kotlin screens, and the one page
//! that is open. The calls wait for the network, without the engine's lock.

use crate::{live, store::Saved, tls};
use serde_json::{Value, json};
use std::sync::Mutex;
use tapkvm_reach::page::{Confirm, PageApi, PageError, PageProxy};

/// The open page's proxy. Gone when the page closes.
static OPEN: Mutex<Option<PageProxy>> = Mutex::new(None);

fn open_page() -> std::sync::MutexGuard<'static, Option<PageProxy>> {
    OPEN.lock().unwrap_or_else(|e| e.into_inner())
}

fn api(b: Option<Saved>) -> Result<PageApi, Value> {
    let b = b.ok_or_else(|| json!({ "error": "This box is not on the list." }))?;
    let token = b.token.clone().ok_or_else(|| json!({ "error": "Sign in to this box first." }))?;
    let target = live::host_port(&b.addr);
    let (pinned, _) = tls::client_config(Some(&b.fp));
    tapkvm_reach::route::register(&target, b.tunnel.as_deref(), pinned.clone());
    tapkvm_reach::route::identify(&target, &b.fp, &b.elsewhere());
    Ok(PageApi { target, pinned, token })
}

/// The answer to the box's question: `kind` is "code", "password", or "" for none yet.
fn confirm(kind: &str, answer: &str) -> Confirm {
    match kind {
        "code" | "password" => Confirm::typed(kind == "code", answer),
        _ => Confirm::default(),
    }
}

fn refused(e: PageError) -> Value {
    let kind = |totp| if totp { "code" } else { "password" };
    match e {
        PageError::Confirm { totp } => json!({ "confirm": kind(totp) }),
        PageError::Wrong { totp, why } => json!({ "confirm": kind(totp), "why": why }),
        PageError::TooOld => json!({ "error": "The box is too old for this. Update it first." }),
        PageError::Failed(why) => json!({ "error": why }),
    }
}

/// Ask the box, and give its answer as JSON.
fn ask<T>(b: Option<Saved>, call: impl AsyncFnOnce(PageApi) -> Result<T, PageError>, done: impl FnOnce(T) -> Value) -> String {
    let r = match api(b) {
        Err(e) => e,
        Ok(a) => match live::block_on(async { Ok(call(a).await) }) {
            Ok(Ok(v)) => done(v),
            Ok(Err(e)) => refused(e),
            Err(e) => json!({ "error": e }),
        },
    };
    r.to_string()
}

/// `{remote, tunnel, canOpen, canChange}` or `{error}`.
pub fn status(b: Option<Saved>) -> String {
    ask(
        b,
        async |a| a.status().await,
        |s| json!({ "remote": s.remote, "tunnel": s.tunnel, "canOpen": s.can_open, "canChange": s.can_change }),
    )
}

/// The switch: `{remote}`, `{confirm, why}` or `{error}`.
pub fn set_remote(b: Option<Saved>, on: bool, kind: &str, answer: &str) -> String {
    let c = confirm(kind, answer);
    ask(b, async |a| a.set_remote(on, &c).await, |on| json!({ "remote": on }))
}

/// Open the page: `{link}` (works once), `{confirm, why}` or `{error}`.
pub fn open(b: Option<Saved>, kind: &str, answer: &str) -> String {
    let c = confirm(kind, answer);
    ask(
        b,
        async |a| a.open(&c).await,
        |p| {
            let link = json!({ "link": p.link() });
            *open_page() = Some(p);
            link
        },
    )
}

/// Close the page: its port and its connections end.
pub fn close() {
    *open_page() = None;
}

#[cfg(test)]
#[path = "admin_page_tests.rs"]
mod tests;
