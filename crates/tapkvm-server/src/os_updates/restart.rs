//! The restart after system updates (D197). A run says whether one is needed.
//! Then a person decides (`ask`), or it comes by itself in the window
//! (`needed`): never while someone controls, records or watches, after a
//! countdown that each app and the page show, and at most once for each run.

use super::{Env, Schedule, State, change, note, state};
use crate::app::App;
use crate::netctl::NetdRequest;
use crate::system_updates::{Run, RunStatus};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use tapkvm_proto::Control;
use tracing::{error, info, warn};

/// The bell item "a restart is needed".
pub const NOTICE: &str = "restart:system_updates";
pub const COUNTDOWN: Duration = Duration::from_secs(300);
pub const POSTPONE_SECS: i64 = 3600;
/// Postpones by an hour, for each window.
pub const POSTPONES: u32 = 3;
/// After this many windows without the restart, an alert.
const MISSED: u32 = 3;
/// As the restart jobs: a device that just started does not restart.
const MIN_UPTIME: u64 = 3600;
/// A restart that was asked for and did not come in this time did not work.
const REQUEST_SECS: i64 = 600;
/// How long the check after the start waits for everything to come up.
pub const CHECK_FOR: Duration = Duration::from_secs(300);
const ACTION: &str = "system.reboot";

/// What to do when the updates need a restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Never,
    /// By itself, in the window.
    Needed,
    /// A person decides.
    Ask,
}

impl Mode {
    pub fn parse(s: &str) -> Self {
        match s {
            "never" => Mode::Never,
            "needed" => Mode::Needed,
            _ => Mode::Ask,
        }
    }
}

/// A restart that comes, in memory: a restart of the server calls it off.
#[derive(Debug, Clone, PartialEq)]
pub struct Countdown {
    pub until: Instant,
    pub reason: String,
}

/// The restart that a run needs. On the disk before the restart.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pending {
    pub run: i64,
    pub reason: String,
    pub since: i64,
    /// The run ended well. After a failed one, only a person restarts.
    clean: bool,
    /// The start of the system in which it is needed.
    boot: String,
    /// Not before this time (postponed).
    after: i64,
    /// Postpones by hand in this window.
    postponed: u32,
    /// The open window that did not have the restart so far.
    window: super::window::Window,
    blocked: String,
    /// Automatic restarts: at most one.
    pub attempts: u32,
    requested_at: i64,
    /// The bell has it.
    told: bool,
}

impl Pending {
    pub fn new(run: &Run, env: &Env) -> Self {
        Pending {
            run: run.id,
            reason: run.restart.reasons.join(". "),
            since: env.now,
            clean: run.status == RunStatus::Done,
            boot: env.boot.clone(),
            ..Default::default()
        }
    }

    /// The helper was asked to restart, and the system goes down now.
    pub fn requested(&self, env: &Env) -> bool {
        self.requested_at > 0 && (0..REQUEST_SECS).contains(&(env.now - self.requested_at))
    }

    /// May it come by itself? With the job off there is no window for it.
    fn automatic(&self, s: &Schedule) -> bool {
        s.restart == Mode::Needed && s.on && self.clean && self.attempts == 0
    }
}

/// The device restarted after the updates.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Check {
    run: i64,
    reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Checked {
    pub at: i64,
    pub run: i64,
    pub ok: bool,
    pub text: String,
}

/// Who would lose the connection: someone who controls, records or watches.
/// Home Assistant and full-screen displays do not count, they get the notice.
pub fn in_use(app: &App) -> Option<String> {
    if let Some(c) = app.kvm.controller() {
        return Some(format!("{} controls the source", c.user));
    }
    if app.recorder.status.lock().unwrap().active {
        return Some("a recording runs".into());
    }
    app.hub.watcher().map(|u| format!("{u} watches"))
}

/// Everything that speaks against an automatic restart now.
async fn blocker(app: &App, env: &Env) -> Option<String> {
    if !env.trusted {
        return Some("the clock is not trusted".into());
    }
    if env.uptime < MIN_UPTIME {
        return Some("the device started less than an hour ago".into());
    }
    if let Some(who) = in_use(app) {
        return Some(who);
    }
    if env.jobs {
        return Some("another job runs".into());
    }
    match &env.backup {
        Some(b) => Some(b.clone()),
        None => crate::jobs::helper_works(app).await,
    }
}

fn call_off(app: &App, why: &str) {
    if app.os_updates.countdown.send_replace(None).is_some() {
        note(app, "system", "-", "system.restart_stopped", super::ID, why);
        info!("restart after system updates called off: {why}");
    }
    change(app, |s| {
        if let Some(p) = &mut s.restart {
            p.blocked = why.into();
        }
    });
}

/// One look: count the windows, start the countdown, restart at its end.
pub async fn look(app: &App, env: &Env) {
    let s = Schedule::load(app);
    let open = s.open(env.now);
    let mut alert = None;
    let p = change(app, |st| {
        let Some(p) = &mut st.restart else {
            st.missed = 0;
            return None;
        };
        if p.window.end > 0 && env.now >= p.window.end {
            if p.automatic(&s) {
                st.missed += 1;
                alert = st.missed.is_multiple_of(MISSED).then(|| (st.missed, p.blocked.clone()));
            }
            (p.window, p.postponed) = (Default::default(), 0);
        }
        if let Some(w) = open.filter(|w| w.start != p.window.start) {
            (p.window, p.postponed) = (w, 0);
        }
        Some(p.clone())
    });
    if let Some((n, why)) = alert {
        let why = if why.is_empty() { "no time was left in the window after the updates".into() } else { why };
        note(app, "system", "-", "system.restart_missed", super::ID, &format!("{n} windows: {why}"));
        error!("the restart after system updates did not happen in {n} windows. The last reason: {why}");
    }
    let Some(p) = p else {
        app.os_updates.countdown.send_if_modified(|c| c.take().is_some());
        return;
    };
    if !p.automatic(&s) {
        app.os_updates.countdown.send_if_modified(|c| c.take().is_some());
        return tell(app, &s, &p, env);
    }
    let running = app.os_updates.countdown.borrow().clone();
    if let Some(c) = running {
        if let Some(who) = in_use(app) {
            call_off(app, &who);
        } else if env.mono >= c.until {
            go(app, env, &s).await;
        }
        return;
    }
    // Room for the whole countdown, or not in this window.
    let room = open.is_some_and(|w| env.now + COUNTDOWN.as_secs() as i64 <= w.end);
    if !room || env.now < p.after {
        return;
    }
    if let Some(why) = blocker(app, env).await {
        change(app, |st| {
            if let Some(p) = &mut st.restart {
                p.blocked = why;
            }
        });
        return;
    }
    // In one step with the look at `after`: a postpone comes before it and
    // counts here, or comes after it and ends the countdown.
    let started = change(app, |st| {
        let go = st.restart.as_ref().is_some_and(|q| env.now >= q.after);
        if go {
            app.os_updates.countdown.send_replace(Some(Countdown { until: env.mono + COUNTDOWN, reason: p.reason.clone() }));
        }
        go
    });
    if started {
        note(app, "system", "-", "system.restart_notice", super::ID, &format!("in {} s: {}", COUNTDOWN.as_secs(), p.reason));
    }
}

/// In `ask`, and when a restart did not work by itself: the bell, once.
fn tell(app: &App, s: &Schedule, p: &Pending, env: &Env) {
    if s.restart == Mode::Never || p.told || env.now < p.after || p.requested(env) {
        return;
    }
    let title = format!("System updates are installed. A restart of the device is needed: {}", p.reason);
    let perm = crate::perm::Perm::SystemManage.key();
    let _ = app.db.notice_alert_link(perm, "warn", &title, NOTICE, "#system/jobs");
    change(app, |st| {
        if let Some(p) = &mut st.restart {
            p.told = true;
        }
    });
}

/// The countdown is over: look at everything again, note the restart on the disk, restart.
async fn go(app: &App, env: &Env, s: &Schedule) {
    if let Some(why) = blocker(app, env).await {
        return call_off(app, &why);
    }
    if s.open(env.now).is_none() {
        return call_off(app, "the window is over");
    }
    let counting = || app.os_updates.countdown.borrow().is_some();
    // The one attempt of this run. It is saved before the restart, so that a
    // device that comes back in a bad state does not restart again and again.
    let mine = change(app, |st| {
        let p = st.restart.as_mut().filter(|p| p.attempts == 0 && env.now >= p.after)?;
        (p.attempts, p.requested_at) = (1, env.now);
        Some(p.run)
    });
    let Some(run) = mine.filter(|_| counting()) else {
        app.os_updates.countdown.send_replace(None);
        return undo(app, None);
    };
    note(app, "system", "-", ACTION, super::ID, &format!("requested after run {run}. Saving to the system disk first"));
    if let Err(e) = crate::api::save_for_power(app) {
        let why = format!("not saved to the system disk ({e})");
        error!("the restart after system updates did not start: {why}");
        undo(app, Some(env.now + POSTPONE_SECS));
        return call_off(app, &why);
    }
    // The save takes seconds on a slow disk.
    if let Some(who) = in_use(app) {
        undo(app, None);
        return call_off(app, &who);
    }
    if !counting() {
        return undo(app, None);
    }
    info!("restarting the device after system updates");
    if let Err(e) = request(app, NetdRequest::Reboot).await {
        note(app, "system", "-", ACTION, super::ID, &e);
        error!("the restart after system updates failed: {e}. TapKVM does not try again by itself");
        change(app, |st| {
            if let Some(p) = &mut st.restart {
                p.requested_at = 0;
            }
        });
    }
    app.os_updates.countdown.send_replace(None);
}

/// No restart happened: the attempt is free again.
fn undo(app: &App, after: Option<i64>) {
    change(app, |st| {
        if let Some(p) = &mut st.restart {
            (p.attempts, p.requested_at) = (0, 0);
            p.after = after.unwrap_or(p.after);
        }
    });
}

async fn request(app: &App, req: NetdRequest) -> Result<(), String> {
    match app.netd.request(&req).await {
        Ok(r) if r.ok => Ok(()),
        Ok(r) => Err(r.error.unwrap_or_else(|| "failed".into())),
        Err(e) => Err(e.to_string()),
    }
}

/// A person restarts the device now: there is something to restart for, and
/// the page says that the restart was theirs. The caller saves and asks the helper.
pub fn by_hand(app: &App, env: &Env) -> Result<(), String> {
    let known = change(app, |st| st.restart.as_mut().map(|p| p.requested_at = env.now).is_some());
    known.then_some(()).ok_or_else(|| "no restart is waiting".into())
}

/// The restart by hand did not start.
pub fn not_restarted(app: &App) {
    change(app, |st| {
        if let Some(p) = &mut st.restart {
            p.requested_at = 0;
        }
    });
}

// ------------------------------------------------------------------ postpone

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Until {
    /// One hour later, at most [`POSTPONES`] times for each window.
    Hour,
    /// The next window ("Later").
    Window,
}

fn left(app: &App) -> u32 {
    state(app).restart.map_or(0, |p| POSTPONES.saturating_sub(p.postponed))
}

/// Not now. The caller checked the right to say so.
pub(crate) fn postpone(app: &App, env: &Env, actor: &str, ip: &str, until: Until) -> Result<i64, String> {
    let s = Schedule::load(app);
    let after = change(app, |st| {
        let p = st.restart.as_mut().ok_or("no restart is waiting")?;
        if p.requested(env) {
            return Err("the device restarts now");
        }
        p.after = match until {
            Until::Hour if p.postponed >= POSTPONES => {
                return Err("already postponed three times in this window. Postpone it to the next window instead");
            }
            Until::Hour => {
                p.postponed += 1;
                env.now + POSTPONE_SECS
            }
            Until::Window => match s.open(env.now) {
                Some(w) => s.next(w.end).start,
                None => s.next(env.now).start,
            },
        };
        p.told = false;
        p.blocked = format!("postponed by {actor}");
        Ok(p.after)
    })?;
    app.os_updates.countdown.send_replace(None);
    let _ = app.db.notice_remove(NOTICE);
    let what = if until == Until::Hour { "by an hour" } else { "to the next window" };
    crate::api::audit(app, actor, ip, "system.restart_postponed", what, "ok");
    Ok(after)
}

/// The notice for one app or page. `allowed`: this person may postpone.
/// `None`: no countdown.
pub fn notice(app: &App, allowed: bool) -> Option<Control> {
    let c = app.os_updates.countdown.borrow().clone()?;
    let seconds = c.until.saturating_duration_since(Instant::now()).as_secs() as u32;
    Some(Control::RestartNotice { seconds: Some(seconds), reason: c.reason, can_postpone: allowed && left(app) > 0 })
}

/// The end of the notice.
pub fn no_notice() -> Control {
    Control::RestartNotice { seconds: None, reason: String::new(), can_postpone: false }
}

/// May this account postpone? The same right as taking control, or the right
/// to manage the system. Read again for each request.
pub fn may_postpone(app: &App, user_id: i64) -> bool {
    use crate::perm::Perm;
    let Ok(perms) = app.db.user_perms(user_id) else { return false };
    (perms.contains(&Perm::KvmControl) || perms.contains(&Perm::SystemManage)) && !crate::api::mfa_blocked(app, user_id, &perms)
}

pub fn view(app: &App, s: &Schedule, st: &State, env: &Env) -> Value {
    let countdown = app.os_updates.countdown.borrow().as_ref().map(|c| c.until.saturating_duration_since(Instant::now()).as_secs());
    json!({
        "mode": s.restart,
        "countdown": countdown,
        "checked": st.checked,
        "pending": st.restart.as_ref().map(|p| json!({
            "run": p.run, "reason": p.reason, "since": p.since,
            "automatic": p.automatic(s), "attempts": p.attempts, "missed": st.missed,
            "after": Some(p.after).filter(|t| *t > env.now),
            "postpones_left": POSTPONES.saturating_sub(p.postponed),
            "blocked": Some(&p.blocked).filter(|b| !b.is_empty()),
            "requested": p.requested(env),
        })),
    })
}

// ------------------------------------------------------------------ after the start

/// What does not work now.
async fn faults(app: &App) -> Vec<String> {
    let mut out = vec![];
    let bind = app.cfg.server.bind.trim_matches(['[', ']']).parse::<std::net::IpAddr>();
    let ip = bind.ok().filter(|ip| !ip.is_unspecified()).unwrap_or(std::net::Ipv4Addr::LOCALHOST.into());
    let port = tokio::net::TcpStream::connect((ip, app.cfg.server.https_port));
    if !matches!(tokio::time::timeout(Duration::from_secs(5), port).await, Ok(Ok(_))) {
        out.push("the admin page does not answer".into());
    }
    if let Err(e) = super::status(app).await {
        out.push(format!("the system helper does not work ({e})"));
    }
    if app.addresses.list.borrow().is_empty() && !has_address(&crate::hwinfo::addresses()) {
        out.push("the device has no network address".into());
    }
    if crate::tunnel::enabled(app) {
        let r = app.netd.request(&NetdRequest::Tunnel { action: "status".into(), token: None }).await;
        if !r.is_ok_and(|r| r.ok && r.data["connected"] == true) {
            out.push("remote access is not connected".into());
        }
    }
    out
}

/// An address that other devices can reach: not loopback, not link-local.
fn has_address(all: &[(String, String)]) -> bool {
    all.iter().filter_map(|(_, a)| a.split('/').next()?.parse::<std::net::IpAddr>().ok()).any(|ip| match ip {
        std::net::IpAddr::V4(v) => !v.is_loopback() && !v.is_link_local(),
        std::net::IpAddr::V6(v) => !v.is_loopback() && v.segments()[0] & 0xffc0 != 0xfe80,
    })
}

/// At the start of the server: if the device restarted since the updates, look
/// for up to `limit` whether everything works, and say so.
pub async fn after_start(app: &App, env: &Env, limit: Duration) {
    let check = change(app, |st| {
        // Also a restart that nobody asked TapKVM for.
        if let Some(p) = st.restart.take_if(|p| !env.boot.is_empty() && !p.boot.is_empty() && p.boot != env.boot) {
            st.check = Some(Check { run: p.run, reason: p.reason });
        }
        st.check.clone()
    });
    let Some(c) = check else { return };
    let _ = app.db.notice_remove(NOTICE);
    let until = Instant::now() + limit;
    let found = loop {
        let found = faults(app).await;
        if found.is_empty() || Instant::now() >= until {
            break found;
        }
        tokio::time::sleep(Duration::from_secs(10).min(limit / 4)).await;
    };
    let ok = found.is_empty();
    let text = if ok { "the admin page, the system helper and the network work".to_string() } else { found.join(". ") };
    note(app, "system", "-", "system.updates_checked", &format!("restart after run {}", c.run), if ok { "ok" } else { &text });
    if ok {
        // In the bell as a finished task: nobody has to do anything.
        let title = "The device restarted after system updates";
        if let Ok(id) = app.db.notice_task("system", crate::perm::Perm::SystemManage.key(), title, "#system/jobs") {
            let _ = app.db.notice_finish(id, true, &text);
        }
        info!("restarted after system updates: {text}");
    } else {
        error!("after the restart for system updates: {text}");
    }
    change(app, |st| {
        st.check = None;
        st.checked = Some(Checked { at: crate::db::unix_now(), run: c.run, ok, text });
    });
    if !ok {
        warn!("the last system updates needed the restart for: {}", c.reason);
    }
}
