//! Access matrix (DECISIONS.md D60): every API route and the permission that
//! guards it, read from the source, so a new route can't slip in without a
//! check and docs/ACCESS.md can't go stale.
//!
//! * Every handler must call a guard (`need`, `need_elev`, `need_users`, `own`,
//!   `caller`) or the setup-hotspot check, or be on [`PUBLIC`] with a reason.
//! * docs/ACCESS.md must match the generated table. After changing routes or
//!   guards, regenerate it with:
//!   `TAPKVM_REGEN_ACCESS=1 cargo test -p tapkvm-server access_matrix`

use crate::perm::Perm;

/// The router (`api/mod.rs`) and every handler file, as one text.
const API_RS: &str = concat!(
    include_str!("../api/mod.rs"),
    include_str!("../api/public.rs"),
    include_str!("../api/sessions.rs"),
    include_str!("../api/admin_page.rs"),
    include_str!("../api/status.rs"),
    include_str!("../api/users.rs"),
    include_str!("../api/logs.rs"),
    include_str!("../api/tunnel.rs"),
    include_str!("../api/notices.rs"),
    include_str!("../api/settings.rs"),
    include_str!("../api/hardware.rs"),
    include_str!("../api/compliance.rs"),
    include_str!("../api/system.rs"),
    include_str!("../api/system_updates.rs"),
    include_str!("../api/firewall.rs"),
    include_str!("../api/update.rs"),
    include_str!("../api/jobs.rs"),
    include_str!("../api/access_review.rs"),
    include_str!("../api/tools.rs"),
);
const API_OPS_RS: &str = include_str!("../api/ops.rs");
const PORTAL_RS: &str = include_str!("../portal.rs");
const ACCESS_MD: &str = include_str!("../../../../docs/ACCESS.md");

/// Handlers anyone may call, and why.
const PUBLIC: &[(&str, &str)] = &[
    ("info_h", "server name and protocol version for apps, but no version number (A7)"),
    ("login", "sign-in, rate-limited per address and username"),
    ("login_code", "one-time code from `tapkvm-server admin login-code` (root only, D50, D188)"),
    ("pair", "redeem a 10-minute pairing code, rate-limited"),
    ("ws_upgrade", "stream. The first message must be a valid token, checked in stream.rs"),
    (
        "console_ws",
        "serial console. The first message must be a single-use console token (issued only to elevated users with console.use), checked in console.rs",
    ),
    (
        "terminal_ws",
        "web terminal. The first message must be a single-use terminal token (issued only to elevated users with terminal.use), checked in terminal.rs",
    ),
];

/// Permissions checked outside the REST API, and where.
const OUTSIDE_REST: &[(Perm, &str)] = &[
    (Perm::StreamView, "app streams: on sign-in and every few seconds while connected (`stream.rs`)"),
    (Perm::PreviewView, "admin-page live preview stream (`stream.rs`)"),
    (Perm::KvmControl, "taking remote control over the stream connection (`stream.rs`, `kvm/mod.rs`)"),
    (
        Perm::SystemManage,
        "postponing the restart after system updates over the stream connection. `kvm.control` may do it too (`stream.rs`, `os_updates/restart.rs`)",
    ),
    (Perm::PowerControl, "waking the source or pressing its power button over the stream connection (`stream.rs`)"),
    (Perm::SettingsManage, "choosing the quality level over the stream connection (`tune.rs`)"),
];
const STREAM_RS: &str = include_str!("../stream.rs");

pub(super) struct Row {
    pub(super) method: String,
    pub(super) path: String,
    pub(super) handler: String,
    pub(super) access: String,
    /// Permissions checked in addition (they change what is shown or allowed).
    also: String,
    pub(super) elevated: &'static str,
}

/// GET routes that always need elevation (for the download guard).
pub(super) fn elevated_get_routes() -> Vec<String> {
    rows().into_iter().filter(|r| r.method == "GET" && r.elevated == "yes").map(|r| r.path).collect()
}

/// Every GET route without a path parameter, for class-wide checks (the
/// secret guard in api_settings.rs).
pub(super) fn get_routes() -> Vec<String> {
    let mut v: Vec<String> =
        rows().into_iter().filter(|r| r.method == "GET" && !r.path.contains(['{', ':', '*'])).map(|r| r.path).collect();
    v.dedup();
    v
}

/// GET routes the secret guard can't read to the end, and why. Downloads are
/// read (they must not carry secrets either).
pub(super) const NOT_JSON_GETS: &[(&str, &str)] =
    &[("/api/events/live", "server-sent events: never ends; carries the same events as /api/events")];

/// Permissions passed to a guard call `name(…, Perm::X)` in `b`.
fn guard_perms(b: &str, name: &str) -> Vec<Perm> {
    let mut out = vec![];
    for part in b.split(&format!("{name}(")).skip(1) {
        // `need(` also matches inside `need_elev(`; the split boundary handles it
        // because we only look at the argument list up to the first ')'.
        let args = part.split(')').next().unwrap_or("");
        for v in args.split("Perm::").skip(1) {
            let v: String = v.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
            if let Some(p) = perm_of(&v) {
                out.push(p);
            }
        }
    }
    out
}

/// Body of `fn name(` in `src` (up to the next top-level function).
fn body<'a>(src: &'a str, name: &str) -> Option<&'a str> {
    let start = [format!("async fn {name}("), format!("\nfn {name}("), format!("\npub(crate) fn {name}(")]
        .iter()
        .find_map(|p| src.find(p.as_str()))?;
    let rest = &src[start + 1..];
    let end = ["\nasync fn ", "\npub async fn ", "\npub(crate) async fn ", "\nfn ", "\npub fn ", "\npub(crate) fn ", "\n#[cfg(test)]"]
        .iter()
        .filter_map(|p| rest.find(p))
        .min()
        .unwrap_or(rest.len());
    Some(&rest[..end])
}

/// The code of the handler `name`.
pub(super) fn handler_body(name: &str) -> &'static str {
    [API_RS, API_OPS_RS, PORTAL_RS].iter().find_map(|s| body(s, name)).unwrap_or("")
}

fn perm_of(variant: &str) -> Option<Perm> {
    Perm::ALL.into_iter().find(|p| format!("{p:?}") == variant)
}

pub(super) fn rows() -> Vec<Row> {
    let mut out = vec![];
    for (src, portal) in [(API_RS, false), (PORTAL_RS, true)] {
        for chunk in src.split(".route(\"").skip(1) {
            let path: String = chunk.chars().take_while(|c| *c != '"').collect();
            let line = chunk.lines().next().unwrap_or("");
            for m in ["get", "post", "put", "delete", "patch"] {
                for part in line.split(&format!("{m}(")).skip(1) {
                    // `module::handler`: the handler name is what follows the last `::`.
                    let h = part.split(')').next().unwrap_or("").rsplit("::").next().unwrap_or("").to_string();
                    if h.is_empty() || !h.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                        continue;
                    }
                    let b = [API_RS, API_OPS_RS, PORTAL_RS].iter().find_map(|s| body(s, &h)).unwrap_or("");
                    // Guarding permissions: arguments of need()/need_elev(); need_users() is users.manage.
                    let plain = guard_perms(&b.replace("need_elev(", "NEED_ELEV("), "need");
                    let elev = guard_perms(b, "need_elev");
                    let mut guards: Vec<Perm> = plain.iter().chain(elev.iter()).copied().collect();
                    if b.contains("need_users(") {
                        guards.push(Perm::UsersManage);
                    }
                    guards.dedup();
                    let mut perms: Vec<&str> = vec![];
                    for p in &guards {
                        if !perms.contains(&p.key()) {
                            perms.push(p.key());
                        }
                    }
                    let mut also: Vec<&str> = vec![];
                    for v in b.split("Perm::").skip(1) {
                        let v: String = v.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
                        if let Some(p) = perm_of(&v)
                            && !perms.contains(&p.key())
                            && !also.contains(&p.key())
                        {
                            also.push(p.key());
                        }
                    }
                    let public = PUBLIC.iter().find(|(n, _)| *n == h);
                    let access = if let Some((_, why)) = public {
                        format!("public: {why}")
                    } else if portal {
                        "setup hotspot only (network access is checked)".into()
                    } else if !perms.is_empty() {
                        perms.join(", ")
                    } else if b.contains("own(") {
                        "your own account (admin-page sign-in)".into()
                    } else if b.contains("caller(") {
                        "any signed-in session".into()
                    } else {
                        "UNGUARDED".into()
                    };
                    // Elevated: need_elev(), or need() with a permission that is always elevated.
                    let always = |ps: &[Perm]| ps.iter().all(|p| p.needs_elevation());
                    let elevated = if guards.is_empty() {
                        if b.contains("own(&app, &h, &m, true)") { "for some changes" } else { "" }
                    } else if (plain.is_empty() || always(&plain)) && !b.contains("need_users(") {
                        if elev.is_empty() && !always(&plain) { "" } else { "yes" }
                    } else if !elev.is_empty() || b.contains("need_users(") || plain.iter().any(|p| p.needs_elevation()) {
                        "for some changes"
                    } else {
                        ""
                    };
                    out.push(Row { method: m.to_uppercase(), path: path.clone(), handler: h, access, also: also.join(", "), elevated });
                }
            }
        }
    }
    out.sort_by(|a, b| (&a.path, &a.method).cmp(&(&b.path, &b.method)));
    out
}

fn render(rows: &[Row]) -> String {
    let mut s = String::from(
        "# Access matrix\n\n\
         Generated from the source by `src/tests/access.rs` (DECISIONS.md D60). Do not edit it by hand.\n\
         Regenerate: `TAPKVM_REGEN_ACCESS=1 cargo test -p tapkvm-server access_matrix`.\n\n\
         *Permission*: what the caller needs (several = depending on what is changed). *Elevated*: the web\n\
         session must also be elevated (password or authenticator again, D30). On top of this, nobody can\n\
         grant a permission they do not hold or act on an account with more permissions (D60).\n\n\
         *Also checks*: permissions that change what the route shows or allows, without guarding it.\n\n\
         | Method | Path | Permission | Elevated | Also checks | Handler |\n|---|---|---|---|---|---|\n",
    );
    for r in rows {
        s.push_str(&format!("| {} | `{}` | {} | {} | {} | `{}` |\n", r.method, r.path, r.access, r.elevated, r.also, r.handler));
    }
    s.push_str("\n## Built-in groups\n\nAn administrator can make more groups. *Elevated*: see above.\n\n| Permission | What it allows | Elevated |");
    let groups = crate::perm::BUILTINS;
    groups.iter().for_each(|g| s.push_str(&format!(" {} |", g.name)));
    s.push_str(&format!("\n|{}\n", "---|".repeat(3 + groups.len())));
    for p in Perm::ALL {
        let i = p.info();
        s.push_str(&format!("| {} | {} | {} |", i.key, i.label, if i.elevation { "yes" } else { "" }));
        groups.iter().for_each(|g| s.push_str(if crate::perm::builtin_perms(g.id).contains(&p) { " yes |" } else { "  |" }));
        s.push('\n');
    }
    s.push_str("\n## Checked outside the REST API\n\n| Permission | Where |\n|---|---|\n");
    for (p, w) in OUTSIDE_REST {
        s.push_str(&format!("| {} | {w} |\n", p.key()));
    }
    s.push_str("\nThe setup hotspot's routes answer only while the hotspot is running. The command line\n(`tapkvm-server admin …`) talks to the server over a local socket.\nOnly root can change something there. The account of the server can only read.\n");
    s
}

#[test]
fn access_matrix() {
    let rows = rows();
    assert!(rows.len() > 100, "parser found only {} routes", rows.len());
    let unguarded: Vec<String> =
        rows.iter().filter(|r| r.access == "UNGUARDED").map(|r| format!("{} {} ({})", r.method, r.path, r.handler)).collect();
    assert!(unguarded.is_empty(), "routes without a permission check (add a guard, or to PUBLIC with a reason): {unguarded:#?}");
    for (h, _) in PUBLIC {
        assert!(rows.iter().any(|r| r.handler == *h), "PUBLIC lists {h}, which no route uses any more");
    }
    // Every permission guards something (else it does nothing): a route, or a
    // check listed in OUTSIDE_REST that really exists in the stream code.
    for p in Perm::ALL {
        let on_route = rows.iter().any(|r| r.access.split(", ").any(|k| k == p.key()));
        let outside = OUTSIDE_REST.iter().any(|(q, _)| *q == p) && STREAM_RS.contains(&format!("Perm::{p:?}"));
        assert!(on_route || outside, "{} guards nothing (no route, not in OUTSIDE_REST)", p.key());
    }
    let md = render(&rows);
    if std::env::var("TAPKVM_REGEN_ACCESS").is_ok() {
        std::fs::write(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/ACCESS.md"), &md).unwrap();
        return;
    }
    assert!(ACCESS_MD == md, "docs/ACCESS.md is out of date: run TAPKVM_REGEN_ACCESS=1 cargo test -p tapkvm-server access_matrix");
}

const TIMEFIX_RS: &str = include_str!("../timefix.rs");
const RESTART_RS: &str = include_str!("../os_updates/restart.rs");

/// Changing routes that don't need an audit entry, and why.
const AUDIT_EXEMPT: &[(&str, &str)] = &[
    ("stream_token", "issues a 60-second token; the viewer connection is logged"),
    ("console_token", "issues a 60-second single-use token; opening and closing the console are audited (`console.open`, `console.close`)"),
    (
        "terminal_token",
        "issues a 60-second single-use token; opening and closing the terminal are audited (`terminal.open`, `terminal.close`)",
    ),
    ("plain_token", "issues a 60-second single-use token; the viewer connection is logged"),
    ("elevate_drop", "ends your own elevation early"),
    ("notices_read", "marks bell items read for the caller only; others see no change (D161)"),
    ("notices_dismiss", "hides bell items for the caller only; the items and the audit trail stay (D161)"),
    ("kvm_test", "asks the keyboard/mouse adapter whether it is there; changes nothing and sends the source no input"),
    ("kvm_firmware", "kvm::firmware_job_now writes the entry, also when the browser that asked goes away (tests/kvm.rs checks it)"),
    ("totp_setup", "starts enrolment; turning the authenticator on is audited"),
    ("wifi_scan", "lists nearby networks; changes nothing"),
    ("power_test_led", "reads a GPIO input before the wiring is saved; drives nothing (D134)"),
    ("scan", "lists nearby networks from the setup hotspot; changes nothing"),
    ("login", "audits inside check_password and on success"),
    ("pair", "audited inside the pairing redemption"),
];

/// Every route that changes something writes the audit trail (SOC 2, D60):
/// directly, or through a helper that does (`netd_audited`, `timefix::apply`).
#[test]
fn every_change_is_audited() {
    let srcs = [API_RS, API_OPS_RS, PORTAL_RS, TIMEFIX_RS, RESTART_RS];
    let audits = |name: &str| srcs.iter().filter_map(|s| body(s, name)).any(|b| b.contains("audit("));
    let mut missing = vec![];
    for r in rows().iter().filter(|r| r.method != "GET") {
        if AUDIT_EXEMPT.iter().any(|(h, _)| *h == r.handler) {
            continue;
        }
        let b = srcs.iter().find_map(|s| body(s, &r.handler)).unwrap_or("");
        let direct = b.contains("audit(");
        // One level of helpers: any function called in the body that audits.
        let via = b
            .split('(')
            .filter_map(|s| s.rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).next())
            .filter(|n| !n.is_empty() && *n != r.handler)
            .any(audits);
        if !direct && !via {
            missing.push(format!("{} {} ({})", r.method, r.path, r.handler));
        }
    }
    assert!(missing.is_empty(), "changing routes without an audit entry (audit it, or add to AUDIT_EXEMPT with a reason): {missing:#?}");
    for (h, _) in AUDIT_EXEMPT {
        assert!(rows().iter().any(|r| r.handler == *h), "AUDIT_EXEMPT lists {h}, which no route uses any more");
    }
}

/// The route and audit checks read the API sources from a list written out by
/// hand (`API_RS` above). A new file under `api/` that isn't added there would
/// silently escape every check in this file, as the firewall's once did.
#[test]
fn every_api_file_is_checked() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/api");
    for e in std::fs::read_dir(&dir).unwrap() {
        let name = e.unwrap().file_name().to_string_lossy().into_owned();
        if !name.ends_with(".rs") {
            continue;
        }
        let text = std::fs::read_to_string(dir.join(&name)).unwrap();
        assert!(
            API_RS.contains(&text) || API_OPS_RS.contains(&text),
            "src/api/{name} is not in API_RS in tests/access.rs (nor API_OPS_RS): its routes escape the access and audit checks"
        );
    }
}

/// D142: refusals are reported once per window, and the next report says how
/// many were left out.
#[test]
fn refusals_are_reported_once_per_window_with_a_count() {
    let l = crate::auth::RateLimiter::new(5, std::time::Duration::from_millis(80));
    assert_eq!(l.refusal("k"), Some(0));
    for _ in 0..7 {
        assert_eq!(l.refusal("k"), None);
    }
    assert_eq!(l.refusal("other"), Some(0), "keys are separate");
    std::thread::sleep(std::time::Duration::from_millis(120));
    assert_eq!(l.refusal("k"), Some(7), "the next window reports the 7 left out");
    assert!(!l.first_refusal("k"));
}
