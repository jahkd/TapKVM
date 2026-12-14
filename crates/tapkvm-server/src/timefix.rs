//! Automatic clock correction (D40). The Pi has no battery-backed clock; NTP
//! is often the only fix, and some networks block it or have no internet.
//! Sources, most trusted first — a synchronised NTP clock is never overridden:
//!
//! 1. **NTP** (systemd-timesyncd). netd adds DHCP-announced servers and the
//!    router (`netd_time.rs`) so LAN-only/VPN sites can sync too.
//! 2. **HTTPS time:** the `Date` header of several HTTPS sites (passes through
//!    firewalls that block UDP 123). Applied only when ≥ 2 sources agree within
//!    3 s (or the single configured one answers). If TLS fails because our clock
//!    is implausible (certificates look "not yet valid"), sources are asked
//!    without certificate checks but then **must** agree and may only move the
//!    clock forward.
//! 3. **Never backwards:** the last trusted time is kept in the database
//!    (written with the normal periodic flush, no extra SD writes); after a
//!    power cut the clock is moved forward to it at start.
//! 4. **An admin's browser:** at web sign-in (and with a GUI button) the
//!    browser's time is used while the clock is untrusted. That also fixes
//!    authenticator codes rejected because of skew (see `api::login`).
//!
//! Every correction is logged, audited (actor `system` or the admin) and shown
//! on the dashboard. Setting the clock is done by netd (root).

use crate::app::App;
use crate::clock::Fix;
use crate::netctl::NetdRequest;
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tracing::{info, warn};

/// Default HTTPS time sources (big, independent operators).
pub const DEFAULT_SOURCES: &[&str] = &["https://www.cloudflare.com", "https://www.google.com", "https://www.apple.com"];
/// Corrections smaller than this are left to NTP.
pub const MIN_CORRECTION_MS: i64 = 2_000;
/// Sources must agree within this.
const AGREE_MS: i64 = 3_000;

// ----------------------------------------------------------------- settings

pub struct TimeSettings {
    pub https_enabled: bool,
    pub https_sources: Vec<String>,
    pub ntp_servers: Vec<String>,
    pub browser_fix: bool,
}

impl TimeSettings {
    pub fn load(app: &App) -> Self {
        let g = |k: &str| app.db.setting(&format!("clock.{k}")).ok().flatten();
        Self {
            https_enabled: g("https_enabled").as_deref() != Some("0"),
            https_sources: g("https_sources")
                .map(|v| crate::lists::urls(crate::lists::split(&v)))
                .filter(|l| !l.is_empty())
                .unwrap_or_else(|| DEFAULT_SOURCES.iter().map(|s| s.to_string()).collect()),
            ntp_servers: g("ntp_servers").map(|v| crate::lists::hosts(crate::lists::split(&v))).unwrap_or_default(),
            browser_fix: g("browser_fix").as_deref() != Some("0"),
        }
    }
}

/// Rewrite saved lists that hold repeats (left by older versions) once, at
/// start, so the database matches what is shown and used; audited.
pub fn clean_saved_lists(app: &App) {
    let mut fixed = vec![];
    for (key, urls) in [("clock.ntp_servers", false), ("clock.https_sources", true)] {
        let Ok(Some(saved)) = app.db.setting(key) else { continue };
        let items = crate::lists::split(&saved);
        let clean = if urls { crate::lists::urls(&items) } else { crate::lists::hosts(&items) };
        if clean.len() < items.len() && app.db.set_setting(key, &clean.join(",")).is_ok() {
            tracing::info!("{key}: duplicates removed ({saved} → {})", clean.join(","));
            fixed.push(format!("{key}={}", clean.join(",")));
        }
    }
    if !fixed.is_empty() {
        let _ = app.db.audit("system", "", "clock.settings", &format!("duplicates removed: {}", fixed.join(", ")), "ok");
    }
}

pub fn valid_source(u: &str) -> bool {
    let Some(rest) = u.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host_ok =
        !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(c)) && !host.starts_with(['.', '-', ':']);
    host_ok && u.len() < 200 && !u.chars().any(|c| c.is_control() || c == ' ' || c == '"')
}

// --------------------------------------------------------------- HTTP date

/// RFC 7231 IMF-fixdate (`Sun, 06 Nov 1994 08:49:37 GMT`) → unix seconds.
pub fn parse_http_date(s: &str) -> Option<i64> {
    let s = s.trim();
    let rest = s.split_once(", ").map(|(_, r)| r).unwrap_or(s);
    let mut it = rest.split_whitespace();
    let day: i64 = it.next()?.parse().ok()?;
    let mtok = it.next()?;
    let mon =
        ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"].iter().position(|m| *m == mtok)? as i64 + 1;
    let year: i64 = it.next()?.parse().ok()?;
    let mut hms = it.next()?.split(':').map(|x| x.parse::<i64>());
    let (h, mi, se) = (hms.next()?.ok()?, hms.next()?.ok()?, hms.next()?.ok()?);
    if it.next()? != "GMT" || !(1..=31).contains(&day) || h > 23 || mi > 59 || se > 60 {
        return None;
    }
    // days_from_civil (Howard Hinnant).
    let y = if mon <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (mon + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + mi * 60 + se)
}

/// `Date:` header from a `curl -I` response.
pub fn date_header(head: &str) -> Option<i64> {
    head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case("date").then(|| parse_http_date(v)).flatten()
    })
}

/// Agreed offset (ms) from per-source offsets: the median, if enough sources
/// lie within [`AGREE_MS`] of it (≥ 2, or all when fewer were asked).
pub fn agree(offsets: &[i64], asked: usize) -> Option<i64> {
    if offsets.is_empty() {
        return None;
    }
    let mut v = offsets.to_vec();
    v.sort_unstable();
    let med = v[v.len() / 2];
    let near = v.iter().filter(|o| (**o - med).abs() <= AGREE_MS).count();
    (near >= 2.min(asked).max(1)).then_some(med)
}

/// Ask one source. Returns our clock's offset in ms (positive = we are behind).
async fn probe(url: &str, insecure: bool) -> Result<i64, String> {
    let mut args = vec!["-sS", "-I", "--max-time", "8", "--proto", "=https"];
    if insecure {
        args.push("-k");
    }
    args.push(url);
    let t0 = crate::events::now_ms();
    let (ok, stdout, stderr) = curl(&args).await?;
    let t1 = crate::events::now_ms();
    if !ok {
        return Err(stderr.trim().to_string());
    }
    let d = date_header(&stdout).ok_or("no Date header")?;
    // The header is truncated to whole seconds: +500 ms is the best estimate.
    Ok(d * 1000 + 500 - (t0 + t1) / 2)
}

/// Run curl: (succeeded, stdout, stderr). Through the test seam on Unix.
#[cfg(unix)]
async fn curl(args: &[&str]) -> Result<(bool, String, String), String> {
    let o = crate::netd_tools::host::output("curl", args, None).await.ok_or("cannot run curl")?;
    Ok((o.ok, o.stdout, o.stderr))
}

#[cfg(not(unix))]
async fn curl(args: &[&str]) -> Result<(bool, String, String), String> {
    let o =
        tokio::process::Command::new("curl").args(args).kill_on_drop(true).output().await.map_err(|e| format!("cannot run curl: {e}"))?;
    Ok((o.status.success(), String::from_utf8_lossy(&o.stdout).into_owned(), String::from_utf8_lossy(&o.stderr).into_owned()))
}

/// Unverified (TLS not checked) sources may move the clock at most this far.
pub const UNVERIFIED_MAX_FORWARD_MS: i64 = 5 * 365 * 86_400_000;

/// Does a curl error look like "our clock makes the certificate look invalid"?
/// Only the two errors a wrong clock produces count. Any other certificate
/// error (self-signed, wrong name, unknown issuer) is what someone in the
/// middle of the connection looks like, and must never lead to asking again
/// without TLS checking.
pub fn is_cert_time_error(e: &str) -> bool {
    let e = e.to_lowercase();
    e.contains("certificate") && (e.contains("not yet valid") || e.contains("expired"))
}

/// Decide on an offset from unverified sources: agreement, forward only, capped.
pub fn unverified_offset(offs: &[i64]) -> Option<i64> {
    agree(offs, 2).filter(|o| *o > 0 && *o <= UNVERIFIED_MAX_FORWARD_MS)
}

/// Query all sources; returns (agreed offset, per-source report, TLS verified).
pub async fn https_offset(sources: &[String], implausible: bool) -> (Option<i64>, Vec<Value>, bool) {
    let run = |insecure: bool| {
        let s: Vec<String> = sources.iter().filter(|u| valid_source(u)).take(6).cloned().collect();
        async move {
            let res = futures_util::future::join_all(s.iter().map(|u| probe(u, insecure))).await;
            s.into_iter().zip(res).collect::<Vec<_>>()
        }
    };
    let mut res = run(false).await;
    let mut insecure = false;
    let cert_trouble = res.iter().any(|(_, r)| r.as_ref().err().is_some_and(|e| is_cert_time_error(e)));
    if res.iter().all(|(_, r)| r.is_err()) && (implausible || cert_trouble) {
        // Certificates can't be checked while our clock is far off (they look
        // "not yet valid"): ask again without TLS verification, but then the
        // answer must agree, only move forward and stays "untrusted".
        res = run(true).await;
        insecure = true;
    }
    let report = res
        .iter()
        .map(|(u, r)| match r {
            Ok(o) => json!({ "source": u, "offset_ms": o, "verified_tls": !insecure }),
            Err(e) => json!({ "source": u, "error": e }),
        })
        .collect();
    let offs: Vec<i64> = res.iter().filter_map(|(_, r)| r.as_ref().ok().copied()).collect();
    let a = if insecure { unverified_offset(&offs) } else { agree(&offs, res.len()) };
    (a, report, !insecure)
}

// ------------------------------------------------------------------- apply

/// Without TOTP proof, an automatic browser correction may move the clock at
/// most this far ahead of max(now, last trusted time).
pub const AUTO_MAX_FORWARD_SECS: i64 = 400 * 86_400;

/// The last trusted time (floor), at least [`crate::clock::EARLIEST_SANE`].
pub fn floor_secs(app: &App) -> i64 {
    app.db.setting("clock.last_good").ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(0).max(crate::clock::EARLIEST_SANE)
}

/// May an *automatic* correction (sign-in) move the clock to `target_ms`?
/// Forward only, never below the last trusted time, and — unless a TOTP code
/// verified at that time vouches for it — at most ~a year ahead. Larger or
/// backward moves need the elevated "Set clock from this browser" button.
pub fn auto_target_ok(app: &App, target_ms: i64, totp_verified: bool) -> Result<(), String> {
    let now_ms = crate::events::now_ms();
    let floor = floor_secs(app);
    if target_ms < now_ms {
        return Err("it would move the clock backwards".into());
    }
    if target_ms / 1000 < floor {
        return Err("it is earlier than the last trusted time".into());
    }
    if !totp_verified && target_ms / 1000 > now_ms.div_euclid(1000).max(floor) + AUTO_MAX_FORWARD_SECS {
        return Err("it is more than a year ahead".into());
    }
    Ok(())
}

/// Set the clock to `target_ms` via netd and record it. `trusted` = from
/// HTTPS or an authenticated admin (not the floor).
/// `ip`: the requesting address for the audit trail ("-" for automatic corrections).
pub async fn apply(app: &App, target_ms: i64, source: &str, actor: &str, ip: &str, trusted: bool) -> Result<i64, String> {
    if app.clock.kernel_synced() == Some(true) {
        return Err("the clock is synchronised by NTP; nothing to correct".into());
    }
    let r = app.netd.request(&NetdRequest::SetClock { unix_ms: target_ms, source: source.into() }).await.map_err(|e| e.to_string())?;
    if !r.ok {
        return Err(r.error.unwrap_or_else(|| "setting the clock failed".into()));
    }
    let delta = r.data["delta_ms"].as_i64().unwrap_or(0);
    let now = crate::db::unix_now();
    app.clock.record(Fix { at: now, source: source.into(), delta_ms: delta, trusted });
    if trusted {
        let _ = app.db.set_setting_quiet("clock.last_good", &now.to_string());
    }
    if delta < 0 {
        // Codes accepted while the clock was ahead must not lock users out now.
        let _ = app.db.clamp_totp_steps(now.div_euclid(30));
    }
    crate::api::audit(app, actor, ip, "clock.set", &format!("{source}: {:+.1} s", delta as f64 / 1000.0), "ok");
    Ok(delta)
}

/// One HTTPS-time attempt (used by the loop and "Sync now").
pub async fn try_https(app: &App) -> Value {
    let st = TimeSettings::load(app);
    if !st.https_enabled {
        return json!({ "skipped": "HTTPS time is turned off" });
    }
    let implausible = crate::db::unix_now() < crate::clock::EARLIEST_SANE;
    let (off, report, verified) = https_offset(&st.https_sources, implausible).await;
    let applied = match off {
        Some(o) if o.abs() >= MIN_CORRECTION_MS => {
            let n = report.iter().filter(|r| r["offset_ms"].is_i64()).count();
            let src = if verified { format!("https ({n} sources)") } else { format!("https, unverified TLS ({n} sources)") };
            match apply(app, crate::events::now_ms() + o, &src, "system", "-", verified).await {
                Ok(d) => json!({ "delta_ms": d }),
                Err(e) => json!({ "error": e }),
            }
        }
        Some(o) => {
            // Within 2 s: the clock is fine, remember that.
            let now = crate::db::unix_now();
            app.clock.record(Fix { at: now, source: "https (checked, no change)".into(), delta_ms: 0, trusted: true });
            let _ = app.db.set_setting_quiet("clock.last_good", &now.to_string());
            json!({ "offset_ms": o, "unchanged": true })
        }
        None => json!({ "error": "sources did not answer or did not agree" }),
    };
    json!({ "sources": report, "result": applied })
}

/// Send the admin's extra NTP servers to netd (it adds DHCP + gateway + pool);
/// with `sync`, also force an NTP query now and wait for the result.
pub async fn push_ntp(app: &App, sync: bool) -> Result<Value, String> {
    let extra = TimeSettings::load(app).ntp_servers;
    match app.netd.request(&NetdRequest::NtpRefresh { extra, sync }).await {
        Ok(r) if r.ok => Ok(r.data),
        Ok(r) => Err(r.error.unwrap_or_default()),
        Err(e) => Err(e.to_string()),
    }
}

/// Source 3, never backwards (power cut without a fake-hwclock save): move the
/// clock forward to the last trusted time if it is behind it. Returns what happened.
pub async fn apply_floor(app: &App) -> Option<Result<i64, String>> {
    let floor: i64 = app.db.setting("clock.last_good").ok().flatten().and_then(|v| v.parse().ok()).unwrap_or(0);
    let now = crate::db::unix_now();
    if !(app.netd.enabled() && app.clock.kernel_synced() != Some(true) && floor > now && floor >= crate::clock::EARLIEST_SANE) {
        return None;
    }
    let r = apply(app, floor * 1000, "last known time", "system", "-", false).await;
    match &r {
        Ok(d) => warn!("clock was behind the last known good time; moved forward {:.0} s", *d as f64 / 1000.0),
        Err(e) => warn!("could not move the clock to the last known time: {e}"),
    }
    Some(r)
}

/// How often NTP is forced to sync (owner: "on bootup ntp sync should be done
/// and hourly too"). timesyncd also polls on its own (every ≤ 34 min).
pub const NTP_SYNC_EVERY: Duration = Duration::from_secs(3600);

/// After a sync from the local network, how often to check whether the
/// internet is back and re-sync from it (owner: "internet ones are a bit
/// preferred" — re-verify "IF WE HAVE INTERNET").
pub const LOCAL_RECHECK_EVERY: Duration = Duration::from_secs(600);

/// Where a forced sync got the time from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NtpVia {
    Internet,
    Local,
    None,
}

/// Forced NTP sync (boot, hourly, after a local-only sync when the internet is
/// back): refresh the server list, make timesyncd query now (internet first,
/// then the local network — netd_time::refresh_ntp), log the outcome.
/// Sync now (Jobs page "Run now"). Ok when a server answered.
pub async fn sync_now(app: &App, why: &str) -> Result<String, String> {
    match ntp_sync(app, why).await {
        NtpVia::Internet => Ok("synchronised from the internet".into()),
        NtpVia::Local => Ok("synchronised from the local network".into()),
        NtpVia::None => Err("no NTP server answered".into()),
    }
}

async fn ntp_sync(app: &App, why: &str) -> NtpVia {
    let t = std::time::Instant::now();
    let via = ntp_sync_inner(app, why).await;
    let by = if why == "run from the Jobs page" { "admin" } else { "schedule" };
    let text = match via {
        NtpVia::Internet => "synchronised from the internet",
        NtpVia::Local => "synchronised from the local network",
        NtpVia::None => "no NTP server answered",
    };
    crate::jobs::record(app, "time_sync", via != NtpVia::None, &format!("{text} ({why})"), t.elapsed().as_millis() as u64, by);
    via
}

async fn ntp_sync_inner(app: &App, why: &str) -> NtpVia {
    match push_ntp(app, true).await {
        Ok(v) if v["sync"]["synced"] == true => {
            let local = v["sync"]["via"] == "local";
            info!("NTP sync ({why}): synchronised from {}", if local { "the local network" } else { "the internet" });
            if local { NtpVia::Local } else { NtpVia::Internet }
        }
        Ok(_) => {
            warn!("NTP sync ({why}): no NTP server answered, internet or local (UDP 123 blocked?); trying HTTPS time");
            NtpVia::None
        }
        Err(e) => {
            warn!("NTP sync ({why}) failed: {e}");
            NtpVia::None
        }
    }
}

/// Cheap "do we have internet?" check: a TCP connection to port 443 of any
/// HTTPS time source within 3 s. No data is sent.
pub async fn internet_up(app: &App) -> bool {
    for src in TimeSettings::load(app).https_sources.iter().take(3) {
        let host = src.trim_start_matches("https://").split(['/', ':']).next().unwrap_or("");
        if host.is_empty() {
            continue;
        }
        if let Ok(Ok(_)) = tokio::time::timeout(Duration::from_secs(3), tokio::net::TcpStream::connect((host, 443))).await {
            return true;
        }
    }
    false
}

/// Background task.
pub async fn run(app: Arc<App>) {
    clean_saved_lists(&app);
    tokio::time::sleep(Duration::from_secs(10)).await;
    apply_floor(&app).await;
    let mut last_https: Option<std::time::Instant> = None;
    let mut via = NtpVia::None;
    if app.netd.enabled() {
        via = ntp_sync(&app, "boot").await;
        if via == NtpVia::None {
            // NTP didn't answer: try HTTPS time now rather than later.
            last_https = Some(std::time::Instant::now());
            let _ = try_https(&app).await;
        }
    }
    let mut last_ntp = std::time::Instant::now();
    let mut last_floor = std::time::Instant::now();
    loop {
        if app.netd.enabled() {
            if last_ntp.elapsed() >= NTP_SYNC_EVERY {
                last_ntp = std::time::Instant::now();
                via = ntp_sync(&app, "hourly").await;
            } else if via == NtpVia::Local && last_ntp.elapsed() >= LOCAL_RECHECK_EVERY && internet_up(&app).await {
                // Synced from the LAN only; the internet is reachable again.
                last_ntp = std::time::Instant::now();
                via = ntp_sync(&app, "internet is back").await;
            }
        }
        let now = crate::db::unix_now();
        let trusted = app.clock.trusted(now);
        if trusted && last_floor.elapsed() >= Duration::from_secs(600) {
            last_floor = std::time::Instant::now();
            let _ = app.db.set_setting_quiet("clock.last_good", &now.to_string());
        }
        let due = last_https.is_none_or(|t| t.elapsed() >= Duration::from_secs(600));
        if !trusted && due && app.netd.enabled() {
            last_https = Some(std::time::Instant::now());
            let r = try_https(&app).await;
            if let Some(e) = r["result"]["error"].as_str() {
                info!("HTTPS time not applied: {e}");
            }
        }
        tokio::time::sleep(Duration::from_secs(60)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Item 12: a saved list with repeats is used once each (first kept, order
    /// kept), so a source isn't probed or counted twice.
    #[test]
    fn saved_lists_are_used_without_repeats() {
        let (app, _rx) = crate::tests::test_app();
        app.db.set_setting("clock.https_sources", "https://a.example,https://a.example, https://A.example/").unwrap();
        app.db.set_setting("clock.ntp_servers", "ntp.lan NTP.lan 10.0.0.1").unwrap();
        let st = TimeSettings::load(&app);
        assert_eq!(st.https_sources, ["https://a.example"]);
        assert_eq!(st.ntp_servers, ["ntp.lan", "10.0.0.1"]);
        assert!(!valid_source("https://"), "no host");
        assert!(!valid_source("https:///x"));
        assert!(valid_source("https://time.example/x"));
        // One source (once) can't make "two agree".
        assert_eq!(agree(&[1000], 1), Some(1000));
    }

    #[test]
    fn http_dates() {
        assert_eq!(parse_http_date("Sun, 06 Nov 1994 08:49:37 GMT"), Some(784_111_777));
        assert_eq!(parse_http_date("Wed, 02 Dec 2026 10:00:00 GMT"), Some(1_796_205_600));
        assert_eq!(
            parse_http_date("Sun, 29 Feb 2032 23:59:59 GMT").map(|t| crate::events::fmt_ts(t * 1000)).as_deref(),
            Some("2032-02-29T23:59:59.000Z")
        );
        assert_eq!(parse_http_date("Sun, 06 Nov 1994 08:49:37 UTC"), None);
        assert_eq!(parse_http_date("garbage"), None);
        assert_eq!(parse_http_date("Sun, 06 Foo 1994 08:49:37 GMT"), None);
        let head = "HTTP/2 200\r\ncontent-type: text/html\r\ndate: Wed, 02 Dec 2026 10:00:00 GMT\r\n\r\n";
        assert_eq!(date_header(head), Some(1_796_205_600));
        assert_eq!(date_header("HTTP/2 200\r\n\r\n"), None);
    }

    #[test]
    fn unverified_sources_are_bounded() {
        assert_eq!(unverified_offset(&[86_400_000, 86_401_000]), Some(86_401_000));
        assert_eq!(unverified_offset(&[-86_400_000, -86_400_500]), None, "never backwards");
        assert_eq!(unverified_offset(&[100 * 365 * 86_400_000, 100 * 365 * 86_400_000]), None, "no 100-year jump (MITM)");
        assert_eq!(unverified_offset(&[86_400_000]), None, "one source is not enough");
        assert!(is_cert_time_error("curl: (60) SSL certificate problem: certificate is not yet valid"));
        assert!(!is_cert_time_error("curl: (6) Could not resolve host: x"));
        assert!(is_cert_time_error("curl: (60) SSL certificate problem: certificate has expired"));
        // What an interceptor produces: never a reason to stop checking.
        for e in [
            "curl: (60) SSL certificate problem: self-signed certificate",
            "curl: (60) SSL certificate problem: unable to get local issuer certificate",
            "curl: (60) SSL: no alternative certificate subject name matches target host name",
            "curl: (35) error:0A000410:SSL routines::sslv3 alert handshake failure (certificate verify failed)",
        ] {
            assert!(!is_cert_time_error(e), "{e}");
        }
    }

    #[test]
    fn agreement() {
        assert_eq!(agree(&[10_000, 10_400, 9_800], 3), Some(10_000));
        assert_eq!(agree(&[10_000, 90_000_000], 2), None, "two sources disagree");
        assert_eq!(agree(&[10_000, 10_500, 90_000_000], 3), Some(10_500), "one liar outvoted");
        assert_eq!(agree(&[5_000], 1), Some(5_000), "single configured source");
        assert_eq!(agree(&[5_000], 3), None, "only one of three answered");
        assert_eq!(agree(&[], 3), None);
    }

    #[test]
    fn settings_defaults_and_sources() {
        let (app, _rx) = crate::tests::test_app();
        let s = TimeSettings::load(&app);
        assert!(s.https_enabled && s.browser_fix && s.ntp_servers.is_empty());
        assert_eq!(s.https_sources.len(), DEFAULT_SOURCES.len());
        app.db.set_setting("clock.https_sources", "https://a.example, https://b.example").unwrap();
        app.db.set_setting("clock.ntp_servers", "ntp.lan 10.0.0.1").unwrap();
        let s = TimeSettings::load(&app);
        assert_eq!(s.https_sources, vec!["https://a.example", "https://b.example"]);
        assert_eq!(s.ntp_servers, vec!["ntp.lan", "10.0.0.1"]);
        assert!(valid_source("https://x.y") && !valid_source("http://x.y") && !valid_source("https://x y"));
    }

    #[tokio::test]
    async fn apply_needs_netd_and_never_overrides_ntp() {
        let (app, _rx) = crate::tests::test_app();
        *app.clock.synced_override.lock().unwrap() = Some(Some(true));
        assert!(apply(&app, 0, "x", "system", "-", true).await.unwrap_err().contains("NTP"));
        *app.clock.synced_override.lock().unwrap() = Some(Some(false));
        assert!(apply(&app, crate::events::now_ms() + 60_000, "x", "system", "-", true).await.is_err(), "no netd in tests");
        assert!(app.clock.last_fix.lock().unwrap().is_none());
    }

    /// The clock check against real HTTPS servers. With the network up it asks
    /// the default sources (an NTP-synced machine is within a few seconds of
    /// them); without it, the same path (curl, the Date header, the offset and
    /// the unverified retry) runs against a local HTTPS server whose clock is
    /// two minutes ahead. Either way it runs: nothing is skipped.
    #[tokio::test]
    async fn live_https_time() {
        crate::testtmp::need_tool("curl");
        if internet_reachable().await {
            let src: Vec<String> = DEFAULT_SOURCES.iter().map(|s| s.to_string()).collect();
            let (off, report, verified) = https_offset(&src, false).await;
            eprintln!("{report:#?}");
            let o = off.expect("default sources agree");
            assert!(o.abs() < 5_000, "an NTP-synced machine should be within a few seconds: {o} ms");
            assert!(verified, "the default sources have valid certificates");
        } else {
            local_https_time().await;
        }
    }

    /// Any default source answers a TCP connection on 443 within 3 s.
    async fn internet_reachable() -> bool {
        for u in DEFAULT_SOURCES {
            let host = u.trim_start_matches("https://");
            let c = tokio::time::timeout(std::time::Duration::from_secs(3), tokio::net::TcpStream::connect((host, 443))).await;
            if matches!(c, Ok(Ok(_))) {
                return true;
            }
        }
        false
    }

    /// A local HTTPS server (TapKVM's own self-signed certificate) answering
    /// with a Date two minutes ahead of ours: the first, verified round fails
    /// on the certificate, the unverified retry measures +120 s.
    async fn local_https_time() {
        const AHEAD_S: i64 = 120;
        let dir = crate::testtmp::dir("timefix-local-https");
        let tls = crate::tls::ensure(&dir, "localhost").unwrap();
        let mut cfg = crate::tls_server::server_config(&tls.cert, &tls.key, crate::tls_server::CipherOrder::Auto).unwrap();
        cfg.alpn_protocols = vec![b"http/1.1".to_vec()];
        let acceptor = tokio_rustls::TlsAcceptor::from(std::sync::Arc::new(cfg));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("https://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let server = tokio::spawn(async move {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            loop {
                let (sock, _) = listener.accept().await.unwrap();
                let acceptor = acceptor.clone();
                tokio::spawn(async move {
                    // A failed handshake is the verified round: curl rejects the certificate.
                    let Ok(mut s) = acceptor.accept(sock).await else { return };
                    let mut req = Vec::new();
                    let mut buf = [0u8; 1024];
                    while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                        match s.read(&mut buf).await {
                            Ok(0) | Err(_) => return,
                            Ok(n) => req.extend_from_slice(&buf[..n]),
                        }
                    }
                    let date = crate::tests::background::http_date(crate::events::now_ms() / 1000 + AHEAD_S);
                    let head = format!("HTTP/1.1 200 OK\r\nDate: {date}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    let _ = s.write_all(head.as_bytes()).await;
                    let _ = s.shutdown().await;
                });
            }
        });
        // Two answers are needed to agree, so the server is asked twice.
        let (off, report, verified) = https_offset(&[url.clone(), url], true).await;
        server.abort();
        eprintln!("{report:#?}");
        assert!(!verified, "a self-signed certificate is not verified: {report:?}");
        assert!(report.iter().all(|r| r["verified_tls"] == false && r["offset_ms"].is_i64()), "{report:?}");
        let o = off.expect("the unverified retry agrees on the local server's time");
        assert!((o - AHEAD_S * 1000).abs() < 2_000, "two minutes ahead: {o} ms");
    }
}
