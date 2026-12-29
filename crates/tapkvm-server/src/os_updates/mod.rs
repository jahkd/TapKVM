//! The monthly job "All other system updates" (D197): when it starts, what
//! speaks against a start, and the record of its end. The run itself belongs to
//! the root helper (`netd_packages/`), so it also goes on without this server.
//!
//! * `window.rs`: when it may start.
//! * `restart.rs`: the restart after it, and the check after the start.
//!
//! What must outlive a restart is one setting ([`KEY_STATE`]). The root helper
//! keeps the truth about a run; [`follow`] brings the two together.

pub mod restart;
pub mod window;

use crate::app::App;
use crate::netctl::NetdRequest;
use crate::system_updates::{Refusal, Run, RunStatus, Scope, SecurityUpdates, Start, Status, Step};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tracing::{error, info, warn};
use window::{Day, Times, Window};

/// The job in System → Jobs.
pub const ID: &str = "system_updates";
/// The row that shows the automatic updates of the system itself.
pub const SECURITY_ID: &str = "security_updates";
pub const KEY_EVERY: &str = "job.system_updates.every";
pub const KEY_DAY: &str = "sysupdates.day";
pub const KEY_FROM: &str = "sysupdates.from";
pub const KEY_TO: &str = "sysupdates.to";
pub const KEY_RESTART: &str = "sysupdates.restart";
pub const KEY_STATE: &str = "sysupdates.state";
/// The actor of a run that the schedule started.
const SCHEDULE: &str = "schedule";
/// A shorter window has no place for a run and the countdown of a restart.
pub const SHORTEST_MINUTES: u32 = 30;
/// After a run that ended without an installation, the next try in the window.
const TRY_AGAIN_SECS: i64 = 1800;
/// How often a run started by hand is looked at.
const POLL: Duration = if cfg!(test) { Duration::from_millis(50) } else { Duration::from_secs(5) };

/// What the job keeps in memory.
pub struct Runtime {
    /// Held while [`KEY_STATE`] is read, changed and written.
    state: Mutex<()>,
    /// Held during a start: one at a time.
    starting: tokio::sync::Mutex<()>,
    /// The restart that comes, for the streams and the page.
    pub countdown: tokio::sync::watch::Sender<Option<restart::Countdown>>,
    /// The system's own automatic updates, as the helper last said.
    security: Mutex<Option<(Instant, SecurityUpdates)>>,
    /// Since when the schedule waits for the right time.
    no_time: Mutex<Option<Instant>>,
}

impl Default for Runtime {
    fn default() -> Self {
        Self {
            state: Default::default(),
            starting: Default::default(),
            countdown: tokio::sync::watch::Sender::new(None),
            security: Default::default(),
            no_time: Default::default(),
        }
    }
}

/// The world as one look sees it. Tests make their own.
#[derive(Debug, Clone)]
pub struct Env {
    pub now: i64,
    pub mono: Instant,
    pub trusted: bool,
    /// The start of the system: another one means that it restarted.
    pub boot: String,
    pub uptime: u64,
    /// A backup that this server makes now.
    pub backup: Option<String>,
    /// Another job works now.
    pub jobs: bool,
    /// The warnings of the power supply (`None`: ask the board when needed).
    pub power: Option<Vec<String>>,
}

impl Env {
    pub fn live(app: &App) -> Self {
        let now = crate::db::unix_now();
        Self {
            now,
            mono: Instant::now(),
            trusted: app.clock.trusted(now),
            boot: std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap_or_default().trim().into(),
            uptime: crate::jobs::uptime_secs(),
            backup: crate::monitor::backup_running(app).map(|(kind, _)| format!("a {kind} backup is being made")),
            jobs: crate::jobs::any_running(),
            power: None,
        }
    }
}

// ------------------------------------------------------------------ settings

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Schedule {
    pub on: bool,
    pub times: Times,
    pub restart: restart::Mode,
}

impl Schedule {
    pub fn load(app: &App) -> Self {
        let get = |key: &str| {
            let saved = app.db.setting(key).ok().flatten().filter(|v| crate::config_schema::validate(key, v).is_ok());
            saved.unwrap_or_else(|| crate::config_schema::find(key).map_or("", |k| k.default).into())
        };
        let time = |key: &str| window::parse_time(&get(key)).unwrap_or_default();
        Self {
            on: get(KEY_EVERY) == "monthly",
            times: Times { day: Day::parse(&get(KEY_DAY)).unwrap_or(Day::Date(1)), from: time(KEY_FROM), to: time(KEY_TO) },
            restart: restart::Mode::parse(&get(KEY_RESTART)),
        }
    }

    pub fn open(&self, now: i64) -> Option<Window> {
        self.times.open(now, &crate::jobs::utc_offset)
    }

    pub fn next(&self, now: i64) -> Window {
        self.times.next(now, &crate::jobs::utc_offset)
    }

    /// Changes when the schedule does.
    fn key(&self) -> String {
        format!("{} {}-{}", self.times.day.key(), self.times.from, self.times.to)
    }

    pub fn text(&self) -> String {
        format!("{}, {} to {}", self.times.day.text(), window::time_text(self.times.from), window::time_text(self.times.to))
    }
}

// ------------------------------------------------------------------ the state

/// Who asked the helper for a run, and when.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Asked {
    by: String,
    at: i64,
    window: Option<Window>,
}

/// Why no run started (not a run itself).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Refused {
    pub at: i64,
    pub code: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Ended {
    pub id: i64,
    pub ok: bool,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// The schedule that applies since `since`. Windows that opened before it do not count.
    schedule: String,
    since: i64,
    /// The open window without a run so far.
    trying: Option<Window>,
    /// The start of the window that had its run.
    done: i64,
    retry_at: i64,
    pub refused: Option<Refused>,
    asked: Option<Asked>,
    /// The run whose end is not recorded yet.
    pub run: Option<i64>,
    by: String,
    /// The step that was reported as slow.
    slow: Option<Step>,
    /// The last run of the helper with a recorded end.
    seen: i64,
    /// That end was "cut off", and the helper did not see it either: the run can still work.
    cut: bool,
    /// The last end: also of a start that failed, which the helper can know nothing about.
    pub last: Option<Ended>,
    pub restart: Option<restart::Pending>,
    /// Windows in a row that passed without the restart. Not in `restart`: each run makes a new one.
    missed: u32,
    /// The device restarted: check it.
    check: Option<restart::Check>,
    pub checked: Option<restart::Checked>,
}

pub fn state(app: &App) -> State {
    app.db.setting(KEY_STATE).ok().flatten().and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
}

/// Change the state in one step. It is on the disk within seconds.
fn change<T>(app: &App, f: impl FnOnce(&mut State) -> T) -> T {
    let _held = app.os_updates.state.lock().unwrap_or_else(|e| e.into_inner());
    let before = state(app);
    let mut s = before.clone();
    let r = f(&mut s);
    if s != before
        && let Err(e) = app.db.set_setting(KEY_STATE, &serde_json::to_string(&s).unwrap_or_default())
    {
        error!("system updates: the state could not be saved: {e:#}");
    }
    r
}

/// After a restore of a backup: its state is about another time. The helper
/// still has the last run, so its end is recorded again.
pub fn forget(app: &App) {
    change(app, |s| *s = State::default());
}

/// An audit entry without the warning (and so the alert) that `api::audit`
/// makes of each result other than "ok".
fn note(app: &App, actor: &str, ip: &str, action: &str, target: &str, result: &str) {
    let actor = if actor == SCHEDULE { "system" } else { actor };
    let cut = |s: &str| s.chars().filter(|c| !c.is_control()).take(300).collect::<String>();
    let (target, result) = (cut(target), cut(result));
    info!("AUDIT {actor}@{ip}: {action} {target} -> {result}");
    if let Err(e) = app.db.audit(actor, ip, action, &target, &result) {
        error!("audit write failed: {e}");
    }
}

/// Ask the helper, and read its answer as `T`.
async fn ask<T: DeserializeOwned>(app: &App, req: NetdRequest) -> Result<T, String> {
    let r = app.netd.request(&req).await.map_err(|e| e.to_string())?;
    if !r.ok {
        return Err(r.error.unwrap_or_else(|| "failed".into()));
    }
    serde_json::from_value(r.data).map_err(|e| format!("the system helper gave an unknown answer ({e})"))
}

pub async fn status(app: &App) -> Result<Status, String> {
    ask(app, NetdRequest::SystemUpdatesStatus).await
}

/// The log of the run `id`, or of the last one.
pub async fn log(app: &App, id: Option<i64>) -> Result<Value, String> {
    ask(app, NetdRequest::SystemUpdatesLog { id }).await
}

// ------------------------------------------------------------------ start

/// Why nothing runs after a [`start`].
#[derive(Debug, Clone, PartialEq)]
pub enum NotStarted {
    /// Not now. This does not count as a run.
    Refused(Refusal),
    /// The run ended before its first step. This counts as a run.
    Failed(String),
}

impl NotStarted {
    pub fn text(&self) -> &str {
        match self {
            NotStarted::Refused(r) => &r.text,
            NotStarted::Failed(e) => e,
        }
    }
}

fn no_time() -> Refusal {
    Refusal::new("clock", "the clock is not trusted. Package signatures and the schedule need the right time")
}

/// What this server knows that speaks against a run now. The helper has its own list.
async fn refusal(app: &App, env: &Env) -> Option<Refusal> {
    if !env.trusted {
        return Some(no_time());
    }
    if app.recorder.status.lock().unwrap().active {
        return Some(Refusal::new("recording", "a recording runs. Try again when it ends"));
    }
    if let Some(b) = &env.backup {
        return Some(Refusal::new("backup", format!("{b}. Try again when it ends")));
    }
    if app.os_updates.countdown.borrow().is_some() || state(app).restart.is_some_and(|p| p.requested(env)) {
        return Some(Refusal::new("restart", "the device restarts in a few minutes"));
    }
    let flags = match &env.power {
        Some(f) => f.clone(),
        None => crate::sysinfo::collect(&app.cfg.network.wifi_iface).await.throttled_flags,
    };
    // Only what the board reports now. A board without this report gives no answer.
    let low = crate::sysinfo::decode_throttled(1);
    flags.iter().any(|f| low.contains(f)).then(|| {
        Refusal::new("power", "the power supply gives too little voltage. An installation could be cut off. Use a stronger supply")
    })
}

/// Start a run. `window`: the open window of the schedule, `None` by hand.
/// By hand it does not wait for a window, but each safety check applies.
pub async fn start(app: &App, env: &Env, by: &str, ip: &str, window: Option<Window>) -> Result<i64, NotStarted> {
    let refused = |r: Refusal| {
        let first = change(app, |s| {
            let first = s.refused.as_ref().is_none_or(|p| p.code != r.code || window.is_none_or(|w| p.at < w.start));
            s.refused = Some(Refused { at: env.now, code: r.code.clone(), text: r.text.clone() });
            first
        });
        // The schedule tries each minute: one entry for each reason in a window.
        if first || window.is_none() {
            note(app, by, ip, "system.updates_refused", &r.code, &r.text);
        }
        Err(NotStarted::Refused(r))
    };
    let Ok(_one) = app.os_updates.starting.try_lock() else {
        return refused(Refusal::new("running", "the system updates start now"));
    };
    if let Some(r) = refusal(app, env).await {
        return refused(r);
    }
    // Saved first: if the answer is lost, `follow` still knows who asked.
    let before = change(app, |s| s.asked.replace(Asked { by: by.into(), at: env.now, window }));
    let r = match app.netd.request(&NetdRequest::SystemUpdatesStart).await {
        Ok(r) => r,
        Err(e) => {
            // It can have started. The next look at the helper finds it.
            warn!("system updates: the system helper did not answer the start: {e}");
            return Err(NotStarted::Refused(Refusal::new(
                "helper",
                "the system helper did not answer. If the updates started, the job shows it",
            )));
        }
    };
    if !r.ok {
        let why = r.error.unwrap_or_else(|| "the updates could not start".into());
        // The helper has a record of most of these. It must not count twice.
        if follow(app, env).await.is_none_or(|f| f.ended.is_none()) {
            let run = Run { id: env.now, status: RunStatus::Failed, finished: env.now, message: why.clone(), ..Default::default() };
            record_end(app, env, &run, false);
        }
        return Err(NotStarted::Failed(why));
    }
    let answer: Start = serde_json::from_value(r.data).unwrap_or_default();
    if let Some(r) = answer.refused {
        // An earlier start whose answer was lost can be the reason. It keeps its place.
        change(app, |s| s.asked = before);
        return refused(r);
    }
    let id = answer.id.unwrap_or(env.now);
    adopt(app, env, id);
    Ok(id)
}

/// The run `id` works: remember it, with the person or window that asked for it.
fn adopt(app: &App, env: &Env, id: i64) {
    let who = change(app, |s| {
        if s.run == Some(id) {
            return None;
        }
        let asked = s.asked.take().filter(|a| (env.now - a.at).abs() < 3600).unwrap_or_default();
        // A run that was called cut off, and works: `by` is already there.
        if !(s.cut && s.seen == id) {
            s.by = if asked.by.is_empty() { "system".into() } else { asked.by };
        }
        (s.run, s.slow, s.refused) = (Some(id), None, None);
        if let Some(w) = asked.window {
            (s.done, s.trying) = (w.start, None);
        }
        Some(s.by.clone())
    });
    if let Some(by) = who {
        note(app, &by, "-", "system.updates_start", &id.to_string(), "ok");
    }
}

// ------------------------------------------------------------------ the end

pub struct Followed {
    pub status: Status,
    /// The end that this look recorded.
    pub ended: Option<Ended>,
}

/// Ask the helper how the run stands, and record its end once. The run can be
/// older than this server: an update or a crash of TapKVM does not end it.
pub async fn follow(app: &App, env: &Env) -> Option<Followed> {
    let status = match status(app).await {
        Ok(s) => s,
        Err(e) => {
            tracing::debug!("system updates: no status from the system helper: {e}");
            return None;
        }
    };
    let mut ended = None;
    if let Some(run) = &status.run {
        if status.running {
            adopt(app, env, run.id);
            if let Some(text) = &status.still_running
                && change(app, |s| s.slow.replace(run.step) != Some(run.step))
            {
                note(app, "system", "-", "system.updates_slow", &run.id.to_string(), text);
                warn!("system updates: {text}");
            }
        } else {
            ended = record_end(app, env, run, true);
        }
    }
    // A start whose answer was lost, and that did not happen.
    change(app, |s| s.asked.take_if(|a| (env.now - a.at).abs() > 600));
    Some(Followed { status, ended })
}

/// Record the end of `run`, once. `helper`: the helper has this run. Its real
/// end also counts after a false "cut off": the restart after it depends on that.
fn record_end(app: &App, env: &Env, run: &Run, helper: bool) -> Option<Ended> {
    let counts = !matches!(run.status, RunStatus::Busy | RunStatus::Refused);
    let ok = run.status == RunStatus::Done;
    let mut text = run.message.trim_end_matches('.').to_string();
    if run.restart.needed {
        text += ". A restart of the device is needed";
    }
    let (by, ended, no_restart) = change(app, |s| {
        let late = helper && s.cut && s.seen == run.id && run.finished > 0;
        if helper && std::mem::replace(&mut s.seen, run.id) == run.id && !late {
            s.run.take_if(|id| *id == run.id);
            return None;
        }
        if helper {
            s.cut = run.finished == 0;
        }
        let asked = s.asked.take().filter(|a| (env.now - a.at).abs() < 3600);
        let by = match (&asked, s.run) {
            (_, Some(id)) if id == run.id => s.by.clone(),
            _ if late => s.by.clone(),
            (Some(a), _) => a.by.clone(),
            _ => "system".into(),
        };
        if let Some(w) = asked.and_then(|a| a.window) {
            (s.done, s.trying) = (w.start, None);
        }
        (s.run, s.slow, s.by) = (None, None, by.clone());
        if !counts && by == SCHEDULE {
            // Not a run of this window: another try later in it.
            s.refused = Some(Refused { at: env.now, code: format!("{:?}", run.status).to_lowercase(), text: run.message.clone() });
            (s.retry_at, s.trying) = (env.now + TRY_AGAIN_SECS, Schedule::load(app).open(env.now).filter(|w| w.start == s.done));
            s.done = 0;
        }
        let ended = Ended { id: run.id, ok, text: text.clone() };
        s.last = Some(ended.clone());
        // An interrupted run did not look whether a restart is needed.
        let mut no_restart = false;
        if helper && counts && run.finished > 0 {
            let here = run.boot_id.is_empty() || run.boot_id == env.boot;
            let need = run.restart.needed && here;
            no_restart = !need && s.restart.is_some();
            s.restart = need.then(|| restart::Pending::new(run, env));
        }
        Some((by, ended, no_restart))
    })?;
    if no_restart {
        let _ = app.db.notice_remove(restart::NOTICE);
    }
    let end = if run.finished > 0 { run.finished } else { env.now };
    let scheduled = by == SCHEDULE;
    note(app, &by, "-", "system.updates_end", &format!("{}: {:?}", run.id, run.status).to_lowercase(), if ok { "ok" } else { &text });
    // Without an installation, a scheduled run has no place in the history: it tries again.
    if counts || !scheduled {
        crate::jobs::record_at(app, ID, ok, &text, (end - run.id).max(0) as u64 * 1000, &by, end);
    }
    if ok {
        info!("system updates: {text}");
    } else if counts && (scheduled || run.status == RunStatus::Interrupted) {
        // An error: in the bell, and in the outgoing alerts.
        error!("system updates failed: {text}");
    } else {
        warn!("system updates: {text}");
    }
    Some(ended)
}

// ------------------------------------------------------------------ the schedule

/// Notice a changed schedule. The window that is open then does not count, the
/// next one does: turning the job on never starts it. The same after a clock
/// that was ahead, or the job would wait until that time.
pub fn settle(app: &App, env: &Env) {
    if !env.trusted {
        return;
    }
    let s = Schedule::load(app);
    let key = if s.on { s.key() } else { String::new() };
    change(app, |st| {
        if st.schedule != key || st.since > env.now + 300 {
            (st.schedule, st.since, st.trying) = (key, env.now, None);
        }
        if st.done > env.now + 300 {
            st.done = 0;
        }
        st.retry_at = st.retry_at.min(env.now + TRY_AGAIN_SECS);
    });
}

/// The window that passed while the clock was not trusted. This server ran, so
/// it is a missed one, not one of a time when the device was off.
fn passed_without_time(app: &App, env: &Env, s: &Schedule) {
    let Some(since) = app.os_updates.no_time.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    let from = env.now - env.mono.saturating_duration_since(since).as_secs() as i64;
    let w = s.next(from);
    change(app, |st| {
        let missed = s.on && w.end <= env.now && w.start >= st.since && st.done != w.start;
        if missed && st.trying.is_none() && st.run.is_none() {
            let r = no_time();
            (st.trying, st.refused) = (Some(w), Some(Refused { at: env.now, code: r.code, text: r.text }));
        }
    });
}

/// One look of the schedule: start in the open window.
pub async fn schedule(app: &App, env: &Env) {
    let s = Schedule::load(app);
    // Without the right time, nothing says whether the window is open.
    if !env.trusted {
        app.os_updates.no_time.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(env.mono);
        return;
    }
    settle(app, env);
    passed_without_time(app, env, &s);
    let over = change(app, |st| st.trying.take_if(|w| env.now >= w.end).map(|_| st.refused.clone()));
    if let Some(why) = over.filter(|_| s.on) {
        let why = why.map_or("TapKVM did not run".into(), |r| r.text);
        note(app, "system", "-", "system.updates_missed", ID, &why);
        error!("system updates: no run in this month's window: {why}");
    }
    let Some(w) = s.open(env.now).filter(|_| s.on) else { return };
    let go = change(app, |st| {
        if w.start < st.since || st.done == w.start || st.run.is_some() {
            return false;
        }
        st.trying = Some(w);
        env.now >= st.retry_at
    });
    if go && let Err(e) = start(app, env, SCHEDULE, "-", Some(w)).await {
        info!("system updates wait: {}", e.text());
    }
}

/// *Run now*: start, and wait for the end (its bell item follows it).
pub async fn run_now(app: &App, by: &str, ip: &str) -> Result<String, String> {
    let id = start(app, &Env::live(app), by, ip, None).await.map_err(|e| e.text().to_string())?;
    wait(app, id).await
}

/// Wait until the run `id` ended.
pub async fn wait(app: &App, id: i64) -> Result<String, String> {
    loop {
        tokio::time::sleep(POLL).await;
        follow(app, &Env::live(app)).await;
        match state(app).last {
            Some(e) if e.id == id => return if e.ok { Ok(e.text) } else { Err(e.text) },
            _ => {}
        }
    }
}

/// Background task: the job, the restart after it, and the check after a start.
pub async fn run(app: Arc<App>) {
    if !app.netd.enabled() {
        return;
    }
    tokio::spawn({
        let app = app.clone();
        async move { restart::after_start(&app, &Env::live(&app), restart::CHECK_FOR).await }
    });
    tokio::time::sleep(Duration::from_secs(10)).await;
    // Also a run that this server knows nothing about.
    let mut known = follow(&app, &Env::live(&app)).await.is_some();
    // As the other jobs: the box settles after the start.
    let mut next = Instant::now() + Duration::from_secs(170);
    loop {
        let env = Env::live(&app);
        if env.mono >= next {
            next = env.mono + Duration::from_secs(60);
            let s = state(&app);
            if !known || s.run.is_some() || s.asked.is_some() {
                known |= follow(&app, &env).await.is_some();
            }
            schedule(&app, &env).await;
        }
        restart::look(&app, &env).await;
        let secs = if app.os_updates.countdown.borrow().is_some() { 1 } else { 5 };
        tokio::time::sleep(Duration::from_secs(secs)).await;
    }
}

// ------------------------------------------------------------------ for the page

/// The row's fields that only this job has, for [`crate::jobs::view`].
pub fn row(app: &App) -> (String, Option<i64>, bool) {
    let s = Schedule::load(app);
    let st = state(app);
    let now = crate::db::unix_now();
    let w = s.next(now);
    // An open window that had its run, or that was open when the job was turned on.
    let used = w.start <= now && (st.done == w.start || w.start < st.since || st.schedule != s.key());
    let next = if used { s.next(w.end) } else { w };
    (if s.on { "monthly" } else { "off" }.into(), s.on.then_some(next.start), st.run.is_some())
}

/// Everything about the job, for its details.
pub async fn details(app: &App) -> Value {
    let env = Env::live(app);
    let helper = match follow(app, &env).await {
        Some(f) => json!(f.status),
        None => json!({ "error": "the system helper did not answer" }),
    };
    let s = Schedule::load(app);
    let st = state(app);
    let (_, next, _) = row(app);
    json!({
        "job": crate::jobs::view(app, crate::jobs::find(ID).expect("the job is listed")),
        "day": s.times.day.key(),
        "from": window::time_text(s.times.from),
        "to": window::time_text(s.times.to),
        "when": s.text(),
        "next": next,
        "clock_trusted": env.trusted,
        "refused": st.refused,
        "helper": helper,
        "restart": restart::view(app, &s, &st, &env),
    })
}

/// The system's own automatic updates. Asked at most once a minute: the page
/// loads the jobs again and again while one works.
pub async fn security(app: &App) -> Option<SecurityUpdates> {
    if let Some((t, s)) = app.os_updates.security.lock().unwrap().as_ref()
        && t.elapsed() < Duration::from_secs(60)
    {
        return Some(s.clone());
    }
    let ask = ask::<SecurityUpdates>(app, NetdRequest::SecurityUpdatesStatus);
    let mut s = tokio::time::timeout(Duration::from_secs(20), ask).await.ok()?.ok()?;
    // dnf's record of the last run is lost at a restart of the device: keep it here.
    let key = |f: &str| format!("job.{SECURITY_ID}.{f}");
    let get = |f: &str| app.db.setting(&key(f)).ok().flatten();
    match (s.last_run, s.last_ok) {
        (Some(run), Some(ok)) if get("last") != Some(run.to_string()) || get("ok").as_deref() != Some(if ok { "1" } else { "0" }) => {
            for (f, v) in [("last", run.to_string()), ("ok", u8::from(ok).to_string()), ("result", s.last_result.clone())] {
                let _ = app.db.set_setting_quiet(&key(f), &v);
            }
        }
        (run, None) => {
            let kept = get("last").and_then(|v| v.parse::<i64>().ok());
            if kept.is_some() && (run.is_none() || run == kept) {
                s.last_run = kept;
                s.last_ok = get("ok").map(|v| v == "1");
                s.last_result = get("result").unwrap_or_default();
            }
        }
        _ => {}
    }
    *app.os_updates.security.lock().unwrap() = Some((Instant::now(), s.clone()));
    Some(s)
}

/// What the settings of the system install, in words. "Security updates only"
/// stands here only when the helper read exactly that.
pub fn security_text(s: &SecurityUpdates) -> String {
    if !s.available {
        return "This system has no automatic security updates of its own. Use the job for all system updates.".into();
    }
    if s.program.is_empty() {
        return "The automatic updates of the system are not installed. Security checks can turn them on.".into();
    }
    let what = match s.scope {
        Scope::Security => "installs security updates only",
        Scope::More => "installs security updates and other updates from its sources",
        Scope::All => "installs all updates",
        Scope::NotInstalled => "looks for updates but does not install them",
        Scope::Unknown => "is there, but TapKVM cannot read what it installs",
    };
    format!("{} {what}. The system does this by itself, and TapKVM only shows it.", s.program)
}

/// The security row: the helper's answer over the stored one of [`crate::jobs::view`].
pub async fn security_row(app: &App, mut row: Value) -> Value {
    let Some(s) = security(app).await else {
        row["schedule"] = json!("unknown");
        return row;
    };
    row["schedule"] = json!(match (s.available, s.on) {
        (false, _) => "not available",
        (_, true) => "on",
        _ => "off",
    });
    row["what"] = json!(security_text(&s));
    // No known result is no failure.
    let known = s.last_ok.is_some();
    row["last"] = json!(s.last_run.filter(|_| known));
    row["ok"] = json!(s.last_ok);
    row["result"] = json!(s.last_result);
    row["next"] = json!(s.next_run.filter(|_| s.on));
    row["security"] = json!(s);
    row
}
