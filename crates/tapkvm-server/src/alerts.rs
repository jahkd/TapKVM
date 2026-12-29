//! Outgoing alerts (G8): webhook (JSON), ntfy (text) and e-mail (SMTP).
//!
//! The admin otherwise only sees problems when looking at the GUI. This task
//! watches the operational log and pushes the important events out:
//! * every event at or above `alerts.min_level` (default `error`): input lost
//!   for > 60 s, flush failures, audit-chain breaks, repeated input failures …
//! * plus selected warnings that matter even at `error` level: the setup
//!   hotspot starting (Wi-Fi fallback), power/throttling problems, a wrong clock,
//!   a step back to the previous version.
//!
//! **Noise control:** events are batched for 10 s; the same message (digits
//! ignored) is sent at most once per 30 min; at most 20 batches per hour.
//! **Offline:** a failed send is kept (bounded) and retried every minute, so a
//! "Wi-Fi fell back to the hotspot" alert arrives once the box is back online.
//!
//! **Transport:** the `curl` binary (installed by setup) does HTTPS, proxies and
//! SMTP(S) without adding a TLS client stack to the server. Secrets go into a
//! 0600 config file in the RAM runtime dir (never on the command line, where
//! `ps` would show them); the body is piped on stdin.

use crate::app::App;
use crate::events::Event;
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::AsyncWriteExt;

/// Warnings that are always alert-worthy (substring match, lower case).
const IMPORTANT_WARNINGS: &[&str] = &["setup hotspot", "power problem", "clock is", "clock:", "went back to the previous version"];
const BATCH: Duration = Duration::from_secs(10);
const SAME_MESSAGE_EVERY: Duration = Duration::from_secs(30 * 60);
const MAX_BATCHES_PER_HOUR: usize = 20;
const MAX_QUEUED_LINES: usize = 100;
const RETRY: Duration = Duration::from_secs(60);

/// Alert destinations, from the `settings` table (`alerts.*`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AlertCfg {
    pub webhook_url: String,
    pub ntfy_url: String,
    pub smtp_url: String,
    pub smtp_user: String,
    pub smtp_password: String,
    pub email_from: String,
    pub email_to: String,
    /// `error` (default) or `warn`.
    pub min_level: String,
    /// Also when the box gets another network address (D192), at each level.
    pub address_change: bool,
}

pub const KEYS: &[&str] =
    &["webhook_url", "ntfy_url", "smtp_url", "smtp_user", "smtp_password", "email_from", "email_to", "min_level", "address_change"];

impl AlertCfg {
    pub fn load(app: &App) -> Self {
        let g = |k: &str| app.db.setting(&format!("alerts.{k}")).ok().flatten().unwrap_or_default();
        Self {
            webhook_url: g("webhook_url"),
            ntfy_url: g("ntfy_url"),
            smtp_url: g("smtp_url"),
            smtp_user: g("smtp_user"),
            smtp_password: g("smtp_password"),
            email_from: g("email_from"),
            email_to: g("email_to"),
            min_level: Some(g("min_level")).filter(|l| l == "warn").unwrap_or_else(|| "error".into()),
            address_change: g("address_change") == "1",
        }
    }

    /// Send this event out? The address change (D192) has a choice of its own.
    pub fn wants(&self, e: &Event) -> bool {
        important(e, &self.min_level) || (self.address_change && e.source == crate::addrwatch::SOURCE)
    }

    pub fn channels(&self) -> Vec<Channel> {
        let mut v = vec![];
        if !self.webhook_url.is_empty() {
            v.push(Channel::Webhook);
        }
        if !self.ntfy_url.is_empty() {
            v.push(Channel::Ntfy);
        }
        if !self.smtp_url.is_empty() && !self.email_to.is_empty() {
            v.push(Channel::Email);
        }
        v
    }
}

/// `local@domain`: both parts, one `@`, no spaces or angle brackets, a real
/// domain (host name or address).
fn valid_email(a: &str) -> bool {
    let Some((local, domain)) = a.split_once('@') else { return false };
    !local.is_empty()
        && !domain.contains('@')
        && !local.chars().any(|c| c.is_whitespace() || "<>\"(),;:".contains(c))
        && crate::lists::valid_host(domain.trim_start_matches('[').trim_end_matches(']'))
}

/// Check one setting value before it is stored. Returns the value to store
/// (recipients each once, item 13) or an error message.
pub fn validate(key: &str, value: &str) -> Result<String, String> {
    // The password as typed (item 16 F6); the mailer's file is line based.
    if key == "smtp_password" {
        if value.contains(['\n', '\r', '\0']) {
            return Err(format!("{key}: line breaks are not allowed"));
        }
        if value.len() > 512 {
            return Err(format!("{key}: too long"));
        }
        return Ok(value.to_string());
    }
    if value.chars().any(|c| c.is_control()) {
        return Err(format!("{key}: control characters are not allowed"));
    }
    if value.len() > 512 {
        return Err(format!("{key}: too long"));
    }
    if value.is_empty() {
        return Ok(String::new());
    }
    let ok = match key {
        "webhook_url" | "ntfy_url" => crate::lists::url_has_host(value, &["https", "http"]),
        "smtp_url" => crate::lists::url_has_host(value, &["smtps", "smtp"]),
        "email_from" | "email_to" => value.split(',').all(|a| valid_email(a.trim())),
        "min_level" => value == "error" || value == "warn",
        "address_change" => value == "0" || value == "1",
        "smtp_user" | "smtp_password" => true,
        _ => return Err(format!("unknown setting {key}")),
    };
    if !ok {
        return Err(match key {
            "webhook_url" | "ntfy_url" => format!("{key}: give a full address with a host, e.g. https://hooks.example/alert"),
            "smtp_url" => format!("{key}: give smtps://host:465 or smtp://host:587"),
            "email_from" | "email_to" => format!("{key}: addresses like name@example.com, separated by commas"),
            _ => format!("{key}: invalid value"),
        });
    }
    Ok(if key == "email_to" { crate::lists::emails(value.split(',')).join(", ") } else { value.to_string() })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Channel {
    Webhook,
    Ntfy,
    Email,
}

fn level_rank(l: &str) -> u8 {
    match l {
        "error" => 3,
        "warn" => 2,
        "info" => 1,
        _ => 0,
    }
}

/// Is this event alert-worthy at `min_level`?
pub fn important(e: &Event, min_level: &str) -> bool {
    if e.source == "alerts" || e.source == "syslog" {
        return false; // never alert about alerting (loops)
    }
    if level_rank(&e.level) >= level_rank(min_level) {
        return true;
    }
    e.level == "warn" && {
        let m = e.message.to_lowercase();
        IMPORTANT_WARNINGS.iter().any(|w| m.contains(w))
    }
}

/// Message with digits removed: "failure #3 after 12 s" ≈ "failure #4 after 15 s".
pub fn dedup_key(msg: &str) -> String {
    msg.chars().filter(|c| !c.is_ascii_digit()).take(200).collect()
}

/// What makes two events the same message. In an address change the digits are the content.
fn same_key(e: &Event) -> String {
    if e.source == crate::addrwatch::SOURCE { e.message.clone() } else { dedup_key(&e.message) }
}

/// Rate limiting and de-duplication.
#[derive(Default)]
pub struct Filter {
    last_sent: HashMap<String, Instant>,
    batches: VecDeque<Instant>,
}

impl Filter {
    /// Was the same message (digits ignored) *delivered* recently?
    pub fn is_dup(&self, e: &Event, now: Instant) -> bool {
        self.last_sent.get(&same_key(e)).is_some_and(|t| now.duration_since(*t) < SAME_MESSAGE_EVERY)
    }

    /// Record a successful delivery: its messages and one batch.
    pub fn delivered(&mut self, events: &[Event], now: Instant) {
        for e in events {
            self.last_sent.insert(same_key(e), now);
        }
        if self.last_sent.len() > 1000 {
            self.last_sent.retain(|_, t| now.duration_since(*t) < SAME_MESSAGE_EVERY);
        }
        self.batches.push_back(now);
    }

    /// May another batch be sent now (hourly cap; only deliveries count)?
    pub fn batch_allowed(&mut self, now: Instant) -> bool {
        while self.batches.front().is_some_and(|t| now.duration_since(*t) > Duration::from_secs(3600)) {
            self.batches.pop_front();
        }
        self.batches.len() < MAX_BATCHES_PER_HOUR
    }
}

/// Quote a value for a curl config file (`--config`): double quotes with
/// backslash escapes, as documented in curl(1) "-K, --config".
pub fn curl_quote(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '"' => o.push_str("\\\""),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if c.is_control() => {}
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// Strip anything that could start a new header line.
fn header_safe(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(200).collect()
}

fn line(e: &Event) -> String {
    format!("{} {} [{}] {}", crate::events::fmt_ts(e.ts), e.level.to_uppercase(), e.source, e.message)
}

fn worst(events: &[Event]) -> &str {
    events.iter().map(|e| e.level.as_str()).max_by_key(|l| level_rank(l)).unwrap_or("info")
}

/// The curl config and stdin body for one channel.
pub fn request(cfg: &AlertCfg, ch: Channel, server: &str, events: &[Event]) -> (String, Vec<u8>) {
    let level = worst(events);
    let title = header_safe(&format!("TapKVM {server}: {} {}", events.len(), if events.len() == 1 { "alert" } else { "alerts" }));
    let text: String = events.iter().map(|e| line(e) + "\n").collect();
    let mut c = String::from("silent\nshow-error\nfail\nmax-time = 20\nconnect-timeout = 10\n");
    match ch {
        Channel::Webhook => {
            c += &format!("url = {}\n", curl_quote(&cfg.webhook_url));
            c += "proto = \"=http,https\"\nheader = \"Content-Type: application/json\"\ndata-binary = \"@-\"\n";
            let body = serde_json::json!({
                "server": server,
                "level": level,
                "title": title,
                "text": text,
                "events": events.iter().map(|e| serde_json::json!({"ts": e.ts, "time": crate::events::fmt_ts(e.ts), "level": e.level, "source": e.source, "message": e.message})).collect::<Vec<_>>(),
            });
            (c, body.to_string().into_bytes())
        }
        Channel::Ntfy => {
            c += &format!("url = {}\n", curl_quote(&cfg.ntfy_url));
            c += "proto = \"=http,https\"\n";
            c += &format!("header = {}\n", curl_quote(&format!("Title: {title}")));
            c += &format!("header = {}\n", curl_quote(if level == "error" { "Priority: high" } else { "Priority: default" }));
            c += "header = \"Tags: warning\"\ndata-binary = \"@-\"\n";
            (c, text.into_bytes())
        }
        Channel::Email => {
            c += &format!("url = {}\n", curl_quote(&cfg.smtp_url));
            c += "proto = \"=smtp,smtps\"\n";
            if cfg.smtp_url.starts_with("smtp://") {
                c += "ssl-reqd\n"; // STARTTLS required: never send the password in clear
            }
            if !cfg.smtp_user.is_empty() {
                c += &format!("user = {}\n", curl_quote(&format!("{}:{}", cfg.smtp_user, cfg.smtp_password)));
            }
            let from = if cfg.email_from.is_empty() { format!("tapkvm@{}", crate::config::hostname()) } else { cfg.email_from.clone() };
            c += &format!("mail-from = {}\n", curl_quote(from.trim()));
            // Each recipient once, also for lists saved before 1.0.14 (item 13).
            for to in crate::lists::emails(cfg.email_to.split(',')) {
                c += &format!("mail-rcpt = {}\n", curl_quote(&to));
            }
            c += "upload-file = \"-\"\n";
            let msg = format!(
                "From: {}\r\nTo: {}\r\nSubject: {}\r\nDate: {}\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{}",
                header_safe(&from),
                header_safe(&cfg.email_to),
                title,
                crate::events::fmt_ts(crate::events::now_ms()),
                text.replace('\n', "\r\n")
            );
            (c, msg.into_bytes())
        }
    }
}

/// Run curl for one request. The config file is 0600 in the RAM runtime dir.
pub(crate) async fn curl(config: &str, body: &[u8]) -> Result<(), String> {
    let dir = crate::app::runtime_dir();
    let path = dir.join(format!("alert-{}-{}.curlrc", std::process::id(), crate::auth::new_token().get(..12).unwrap_or("x")));
    {
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        use std::io::Write;
        o.open(&path).and_then(|mut f| f.write_all(config.as_bytes())).map_err(|e| format!("cannot write curl config: {e}"))?;
    }
    let res = async {
        let mut child = tokio::process::Command::new("curl")
            .arg("--config")
            .arg(&path)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| format!("cannot run curl: {e}"))?;
        if let Some(mut si) = child.stdin.take() {
            let _ = si.write_all(body).await;
        }
        let out = tokio::time::timeout(Duration::from_secs(30), child.wait_with_output())
            .await
            .map_err(|_| "curl timed out".to_string())?
            .map_err(|e| e.to_string())?;
        if out.status.success() { Ok(()) } else { Err(format!("curl {}: {}", out.status, String::from_utf8_lossy(&out.stderr).trim())) }
    }
    .await;
    let _ = std::fs::remove_file(&path);
    res
}

/// Send `events` to every configured channel. Returns per-channel results.
pub async fn deliver(cfg: &AlertCfg, server: &str, events: &[Event]) -> Vec<(Channel, Result<(), String>)> {
    let mut out = vec![];
    for ch in cfg.channels() {
        let (c, body) = request(cfg, ch, server, events);
        out.push((ch, curl(&c, &body).await));
    }
    out
}

/// Background task: watch the log, batch, filter, deliver, retry. `found`: errors of the
/// start, from before this task listened.
pub async fn run(app: Arc<App>, found: Vec<Event>) {
    let mut rx = app.events.subscribe();
    let mut found = found.into_iter();
    let mut filter = Filter::default();
    let mut queue: Vec<Event> = vec![];
    let mut first_at: Option<Instant> = None;
    let mut retry_at: Option<Instant> = None;
    let mut last_fail_logged: Option<Instant> = None;
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            r = async { match found.next() { Some(e) => Ok(e), None => rx.recv().await } } => match r {
                Ok(e) => {
                    let cfg = AlertCfg::load(&app);
                    if cfg.channels().is_empty() || !cfg.wants(&e) || filter.is_dup(&e, Instant::now()) {
                        continue;
                    }
                    // Same message already waiting (e.g. repeated while offline): keep one.
                    let k = same_key(&e);
                    if queue.len() < MAX_QUEUED_LINES && !queue.iter().any(|q| same_key(q) == k) {
                        queue.push(e);
                    }
                    first_at.get_or_insert_with(Instant::now);
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return,
            },
            _ = tick.tick() => {
                let now = Instant::now();
                let due = first_at.is_some_and(|t| now.duration_since(t) >= BATCH) && retry_at.is_none_or(|t| now >= t);
                if !due || queue.is_empty() || !filter.batch_allowed(now) {
                    continue;
                }
                let cfg = AlertCfg::load(&app);
                let results = deliver(&cfg, &app.server_name(), &queue).await;
                let failed: Vec<String> = results.iter().filter_map(|(c, r)| r.as_ref().err().map(|e| format!("{c:?}: {e}"))).collect();
                if failed.is_empty() || failed.len() < results.len() {
                    // Delivered (to at least one channel).
                    filter.delivered(&queue, now);
                    queue.clear();
                    first_at = None;
                    retry_at = None;
                }
                if !failed.is_empty() {
                    if queue.is_empty() {
                        retry_at = None;
                    } else {
                        retry_at = Some(now + RETRY);
                    }
                    if last_fail_logged.is_none_or(|t| now.duration_since(t) > Duration::from_secs(600)) {
                        last_fail_logged = Some(now);
                        tracing::warn!(target: "alerts", "alert delivery failed ({}). TapKVM tries again later", failed.join(", "));
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(level: &str, source: &str, msg: &str) -> Event {
        Event { ts: 1_780_000_000_000, level: level.into(), source: source.into(), message: msg.into() }
    }

    #[test]
    fn importance_and_loops() {
        assert!(important(&ev("error", "input", "HDMI input still unavailable after 60 s"), "error"));
        assert!(!important(&ev("warn", "input", "input unstable"), "error"));
        assert!(important(&ev("warn", "input", "input unstable"), "warn"));
        assert!(important(&ev("warn", "netd", "setup hotspot 'TapKVM-Setup-ab12' started (offline)"), "error"));
        assert!(important(&ev("warn", "monitor", "power problem: under-voltage now"), "error"));
        assert!(!important(&ev("error", "alerts", "alert delivery failed"), "warn"), "no alert loops");
        assert!(!important(&ev("info", "x", "hello"), "warn"));
    }

    #[test]
    fn dedup_and_hourly_cap() {
        let mut f = Filter::default();
        let t = Instant::now();
        let a = ev("error", "input", "failure #3 after 12 s");
        assert!(!f.is_dup(&a, t));
        f.delivered(std::slice::from_ref(&a), t);
        assert!(f.is_dup(&ev("error", "input", "failure #4 after 15 s"), t + Duration::from_secs(60)), "digits ignored");
        assert!(!f.is_dup(&a, t + SAME_MESSAGE_EVERY + Duration::from_secs(1)), "window passes");
        assert!(!f.is_dup(&ev("error", "db", "flush failed"), t), "other messages unaffected");
        // Failed attempts don't count against the cap; deliveries do.
        for _ in 0..100 {
            assert!(f.batch_allowed(t), "checking alone never uses up the cap");
        }
        for i in 1..MAX_BATCHES_PER_HOUR {
            f.delivered(&[], t + Duration::from_secs(i as u64));
        }
        assert!(!f.batch_allowed(t + Duration::from_secs(100)));
        assert!(f.batch_allowed(t + Duration::from_secs(3700)), "window slides");
    }

    /// Digits are the content of an address change: another address is another message.
    #[test]
    fn a_second_address_change_is_not_a_repeat() {
        let mut f = Filter::default();
        let t = Instant::now();
        let e = |to: &str| ev("info", crate::addrwatch::SOURCE, &format!("the network address changed from 192.168.1.20 to {to}"));
        f.delivered(&[e("192.168.1.35")], t);
        assert!(f.is_dup(&e("192.168.1.35"), t));
        assert!(!f.is_dup(&e("192.168.1.36"), t));
    }

    #[test]
    fn curl_quoting_cannot_inject_options() {
        assert_eq!(curl_quote(r#"a"b\c"#), r#""a\"b\\c""#);
        let q = curl_quote("https://x/\"\nurl = \"https://evil\"");
        assert!(!q[1..q.len() - 1].contains("\"\n") && !q.contains('\n'), "{q}");
        assert_eq!(q.matches('"').count() - q.matches("\\\"").count(), 2, "exactly one quoted value: {q}");
    }

    #[test]
    fn validation() {
        assert!(validate("webhook_url", "https://hooks.example/x").is_ok());
        assert!(validate("webhook_url", "file:///etc/shadow").is_err());
        assert!(validate("ntfy_url", "http://ntfy.lan/tapkvm").is_ok());
        assert!(validate("smtp_url", "smtps://mail.example:465").is_ok());
        assert!(validate("smtp_url", "https://mail").is_err());
        assert!(validate("email_to", "a@b.c, d@e.f").is_ok());
        assert!(validate("email_to", "Bob <a@b.c>").is_err());
        assert!(validate("webhook_url", "https://x\nheader = y").is_err());
        assert!(validate("min_level", "info").is_err());
        assert!(validate("webhook_url", "").is_ok(), "empty = off");
        assert!(validate("nope", "x").is_err());
    }

    #[test]
    fn request_bodies() {
        let cfg = AlertCfg {
            webhook_url: "https://h/x".into(),
            ntfy_url: "https://ntfy.sh/t".into(),
            smtp_url: "smtp://mail:587".into(),
            smtp_user: "u".into(),
            smtp_password: "p\"w".into(),
            email_to: "a@b.c, d@e.f".into(),
            min_level: "error".into(),
            ..Default::default()
        };
        assert_eq!(cfg.channels(), vec![Channel::Webhook, Channel::Ntfy, Channel::Email]);
        let evs = [ev("warn", "netd", "setup hotspot started"), ev("error", "input", "HDMI lost\r\nBcc: x@y")];
        let (c, b) = request(&cfg, Channel::Webhook, "box", &evs);
        assert!(c.contains("url = \"https://h/x\"") && c.contains("proto = \"=http,https\""));
        let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
        assert_eq!((v["level"].as_str(), v["events"].as_array().unwrap().len()), (Some("error"), 2));
        let (c, b) = request(&cfg, Channel::Ntfy, "box", &evs);
        assert!(c.contains("Priority: high") && c.contains("Title: TapKVM box: 2 alerts"));
        assert!(String::from_utf8(b).unwrap().contains("HDMI lost"));
        let (c, b) = request(&cfg, Channel::Email, "box", &evs);
        assert!(c.contains("ssl-reqd"), "STARTTLS required for smtp://");
        assert!(c.contains(r#"user = "u:p\"w""#));
        assert_eq!(c.matches("mail-rcpt").count(), 2);
        let m = String::from_utf8(b).unwrap();
        let headers = m.split("\r\n\r\n").next().unwrap();
        assert!(!headers.contains("Bcc"), "event text cannot add headers: {headers}");
    }

    /// Item 13: an address needs a host (and a port other than 0); an e-mail
    /// address needs both parts.
    #[test]
    fn addresses_need_a_host_and_a_domain() {
        for (k, v) in [
            ("webhook_url", "https://"),
            ("webhook_url", "http://"),
            ("webhook_url", "https:///x"),
            ("webhook_url", "https://h:0/x"),
            ("webhook_url", "https://:443/x"),
            ("ntfy_url", "https://?t"),
            ("smtp_url", "smtps://"),
            ("smtp_url", "smtp://:587"),
            ("email_to", "@"),
            ("email_to", "a@"),
            ("email_to", "@b"),
            ("email_to", "a b@c"),
            ("email_to", "a@b, @c"),
            ("email_from", "a@@b"),
        ] {
            assert!(validate(k, v).is_err(), "{k}={v} accepted");
        }
        for (k, v) in [
            ("webhook_url", "https://hooks.example/x?y=1"),
            ("webhook_url", "https://[fd00::1]:8443/h"),
            ("ntfy_url", "https://ntfy.sh/topic"),
            ("smtp_url", "smtp://mail.lan:587"),
            ("email_to", "me@example.com, ops@example.org"),
            ("email_from", "tapkvm@box"),
        ] {
            assert!(validate(k, v).is_ok(), "{k}={v} refused");
        }
    }

    /// Item 13: a recipient written twice (or in other letter case) gets one copy.
    #[test]
    fn each_recipient_gets_one_copy() {
        let cfg =
            AlertCfg { smtp_url: "smtps://mail:465".into(), email_to: "a@x.org, A@x.org,b@x.org, a@x.org".into(), ..Default::default() };
        let (c, _) = request(&cfg, Channel::Email, "box", &[ev("error", "input", "x")]);
        assert_eq!(c.matches("mail-rcpt").count(), 2, "{c}");
    }

    /// Real delivery through `curl` to a local HTTP listener.
    #[tokio::test]
    async fn webhook_delivery_via_curl() {
        crate::testtmp::need_tool("curl");
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            use tokio::io::AsyncReadExt;
            let (mut s, _) = l.accept().await.unwrap();
            let mut buf = vec![0u8; 65536];
            let mut got = Vec::new();
            loop {
                let n = s.read(&mut buf).await.unwrap();
                got.extend_from_slice(&buf[..n]);
                let t = String::from_utf8_lossy(&got).to_string();
                if let Some(i) = t.find("\r\n\r\n") {
                    let len: usize = t
                        .lines()
                        .find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap()))
                        .unwrap_or(0);
                    if got.len() >= i + 4 + len {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            s.write_all(b"HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n").await.unwrap();
            String::from_utf8(got).unwrap()
        });
        let cfg = AlertCfg { webhook_url: format!("http://127.0.0.1:{port}/hook"), ..Default::default() };
        let r = deliver(&cfg, "box", &[ev("error", "db", "flush failed")]).await;
        assert_eq!(r.len(), 1);
        assert!(r[0].1.is_ok(), "{:?}", r[0].1);
        let req = server.await.unwrap();
        assert!(req.starts_with("POST /hook"), "{req}");
        assert!(req.contains("\"message\":\"flush failed\""), "{req}");
    }
}
