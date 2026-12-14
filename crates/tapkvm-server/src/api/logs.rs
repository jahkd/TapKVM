//! Event log and audit trail: list, live stream, export, verify.
//!
//! Part of the REST API (`api/mod.rs` has the router, the guards and the error type).

use super::*;

// ------------------------------------------------------------ events & audit

#[derive(Deserialize)]
pub(crate) struct EvQ {
    level: Option<String>,
    q: Option<String>,
    limit: Option<u32>,
    /// `ts:id` of the last row seen (P-C5), or a plain timestamp (older than it).
    before: Option<String>,
}

/// The `before` cursor: `ts:id`, or `ts` alone (every row older than it).
fn event_cursor(b: Option<&str>) -> Result<Option<(i64, i64)>, ApiErr> {
    let Some(b) = b.filter(|b| !b.is_empty()) else { return Ok(None) };
    let bad = || ApiErr::bad("before: a timestamp, or timestamp:id");
    match b.split_once(':') {
        Some((ts, id)) => Ok(Some((ts.parse().map_err(|_| bad())?, id.parse().map_err(|_| bad())?))),
        None => Ok(Some((b.parse().map_err(|_| bad())?, i64::MIN))),
    }
}

pub(crate) fn flush_events(app: &App) {
    let p = app.events.take_pending();
    let _ = app.db.insert_events(&p);
}

pub(crate) async fn events(State(app): St, h: HeaderMap, m: Method, Query(q): Query<EvQ>) -> R {
    need(&app, &h, &m, Perm::LogsView)?;
    flush_events(&app);
    let v = app.db.query_events_page(
        q.level.as_deref().unwrap_or("info"),
        q.q.as_deref().unwrap_or(""),
        q.limit.unwrap_or(200).min(5000),
        event_cursor(q.before.as_deref())?,
    )?;
    Ok(Json(json!(v)))
}

pub(crate) fn attachment(name: &str, ctype: &str, body: Body) -> Response {
    let safe: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c)).collect();
    ([(header::CONTENT_TYPE, ctype.to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{safe}\""))], body)
        .into_response()
}

/// The **full** operational log as text (D32).
pub(crate) async fn events_download(
    State(app): St,
    h: HeaderMap,
    m: Method,
    ConnectInfo(addr): Ip,
    Query(q): Query<EvQ>,
) -> Result<Response, ApiErr> {
    let a = need(&app, &h, &m, Perm::LogsView)?;
    flush_events(&app);
    let v = app.db.query_events(q.level.as_deref().unwrap_or("info"), q.q.as_deref().unwrap_or(""), 0, None)?;
    let mut out = String::with_capacity(v.len() * 100);
    for e in v.iter().rev() {
        out.push_str(&format!("{}\t{}\t{}\t{}\n", crate::events::fmt_ts(e.ts), e.level, e.source, e.message));
    }
    audit(&app, &a.username, &ip_of(&addr), "logs.download", &format!("{} events", v.len()), "ok");
    Ok(attachment(&format!("tapkvm-log-{}.txt", unix_now()), "text/plain; charset=utf-8", Body::from(out)))
}

pub(crate) async fn events_live(State(app): St, h: HeaderMap, m: Method) -> Result<impl IntoResponse, ApiErr> {
    let s = need(&app, &h, &m, Perm::LogsView)?;
    let hash = cookie_token(&h).map(|t| auth::token_hash(&t)).unwrap_or_default();
    let uid = s.user_id;
    let mut rx = app.events.subscribe();
    let app2 = app.clone();
    // Ends when the sign-in ends or logs.view is taken away (security review
    // A2), checked every 10 s without counting as activity.
    let still_allowed = move || app2.sessions.web_alive(&hash) && app2.db.user_perms(uid).is_ok_and(|p| p.contains(&Perm::LogsView));
    let s = async_stream::stream! {
        let mut check = tokio::time::interval(std::time::Duration::from_secs(10));
        loop {
            tokio::select! {
                e = rx.recv() => match e {
                    Ok(e) => yield Ok::<_, std::convert::Infallible>(SseEvent::default().data(serde_json::to_string(&e).unwrap_or_default())),
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                },
                _ = check.tick() => if !still_allowed() { break },
            }
        }
    };
    Ok(Sse::new(s).keep_alive(KeepAlive::default()))
}

#[derive(Deserialize)]
pub(crate) struct AuQ {
    q: Option<String>,
    limit: Option<u32>,
    before: Option<i64>,
}

pub(crate) async fn audit_list(State(app): St, h: HeaderMap, m: Method, Query(q): Query<AuQ>) -> R {
    need(&app, &h, &m, Perm::AuditView)?;
    Ok(Json(json!(app.db.audit_list(q.limit.unwrap_or(200).min(5000), q.before, q.q.as_deref().unwrap_or(""))?)))
}

pub(crate) async fn audit_verify(State(app): St, h: HeaderMap, m: Method) -> R {
    need(&app, &h, &m, Perm::AuditView)?;
    Ok(Json(json!(app.db.audit_verify()?)))
}

pub(crate) async fn audit_download(State(app): St, h: HeaderMap, m: Method, ConnectInfo(addr): Ip) -> Result<Response, ApiErr> {
    let a = need(&app, &h, &m, Perm::AuditView)?;
    let rows = app.db.audit_list(0, None, "")?;
    let check = app.db.audit_verify()?;
    let mut out = format!(
        "# TapKVM audit trail — {} rows — chain {}\nid,time,actor,ip,action,target,result,sha256\n",
        check.rows,
        if check.ok { "VERIFIED" } else { "BROKEN" }
    );
    // Quoted, and never a formula when opened in a spreadsheet (P-C20).
    let csv = |s: &str| format!("\"{}\"", super::access_review::formula_safe(s).replace('"', "\"\""));
    for r in rows.iter().rev() {
        out.push_str(&format!(
            "{},{},{},{},{},{},{},{}\n",
            r.id,
            crate::events::fmt_ts(r.ts),
            csv(&r.actor),
            csv(&r.ip),
            csv(&r.action),
            csv(&r.target),
            csv(&r.result),
            r.hash
        ));
    }
    audit(&app, &a.username, &ip_of(&addr), "audit.download", &format!("{} rows", rows.len()), "ok");
    Ok(attachment(&format!("tapkvm-audit-{}.csv", unix_now()), "text/csv; charset=utf-8", Body::from(out)))
}
