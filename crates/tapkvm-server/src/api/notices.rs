//! The bell (D161): what the caller may see, and marking items read or dismissed.
//!
//! Part of the REST API (`api/mod.rs` has the router, the guards and the error type).
//! Every read filters by the caller's permissions as they are now; an item the
//! caller may not see cannot be marked either (404, as for something that does
//! not exist).

use super::*;

fn view(n: &crate::db::Notice, read: bool) -> Value {
    json!({
        "id": n.id, "kind": n.kind, "actor": n.actor, "title": n.title, "link": n.link, "state": n.state,
        "step": n.step, "progress": n.progress, "result": n.result, "count": n.count,
        "created": n.created, "updated": n.updated, "finished": n.finished, "read": read,
    })
}

pub(crate) fn unread(app: &App, s: &Session) -> i64 {
    app.db.notices_for(s.user_id, &s.username, &s.perms).map(|v| v.iter().filter(|(_, r)| !r).count() as i64).unwrap_or(0)
}

pub(crate) async fn notices_get(State(app): St, h: HeaderMap, m: Method) -> R {
    let (s, _) = own(&app, &h, &m, false)?;
    let items: Vec<Value> = app.db.notices_for(s.user_id, &s.username, &s.perms)?.iter().map(|(n, r)| view(n, *r)).collect();
    let unread = items.iter().filter(|i| i["read"] == false).count();
    Ok(Json(json!({ "items": items, "unread": unread })))
}

#[derive(Deserialize, Default)]
pub(crate) struct Marks {
    #[serde(default)]
    ids: Vec<i64>,
    #[serde(default)]
    all: bool,
}

fn mark(app: &App, s: &Session, b: Marks, dismiss: bool) -> R {
    let seen: Vec<i64> = app.db.notices_for(s.user_id, &s.username, &s.perms)?.into_iter().map(|(n, _)| n.id).collect();
    let ids = if b.all {
        seen
    } else {
        if b.ids.is_empty() || b.ids.len() > 500 {
            return Err(ApiErr::bad("name the items (ids), or all"));
        }
        if b.ids.iter().any(|id| !seen.contains(id)) {
            return Err(ApiErr::not_found());
        }
        b.ids
    };
    app.db.notices_mark(s.user_id, &ids, dismiss)?;
    Ok(Json(json!({ "ok": true, "marked": ids.len() })))
}

pub(crate) async fn notices_read(State(app): St, h: HeaderMap, m: Method, Json(b): Json<Marks>) -> R {
    let (s, _) = own(&app, &h, &m, false)?;
    mark(&app, &s, b, false)
}

pub(crate) async fn notices_dismiss(State(app): St, h: HeaderMap, m: Method, Json(b): Json<Marks>) -> R {
    let (s, _) = own(&app, &h, &m, false)?;
    mark(&app, &s, b, true)
}
