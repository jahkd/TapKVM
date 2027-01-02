//! Which H.264 encoder this machine uses, tested with real encodes (1.6.0).
//!
//! * [`Encoders::choose`] at the start: the encoders in the order of
//!   `pipeline::auto_order`, each with a short encode. The first that works is used.
//! * [`Encoders::fall_back`] while the server runs: the encoder in use keeps failing,
//!   so the next one that works takes over, hardware before software.
//! * [`run`] in the background: tests the others for the admin page, and measures on a
//!   PC once how fast the selected one is. Never on an ARM board.
//! * [`Encoders::limit`]: what the selected encoder can do. The ladder uses it.
//!
//! One encode at a time: a small board has one video engine, and two measurements at
//! the same time would be wrong.

use crate::app::{App, SupervisorCmd};
use crate::config::Config;
use crate::gpu;
use crate::pipeline::limit::{EncoderLimit, Machine, Speed, encoder_limit};
use crate::pipeline::second::{self, SecondStream};
use crate::pipeline::{self, Backend, Candidate, Encoder, VA_DRIVER_VAR, trial};
use crate::quality::Level;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::OwnedMutexGuard;
use tracing::{error, info, warn};

/// The measured speeds in the database (a JSON list of [`Speed`], the last one first).
pub const KEY_SPEED: &str = "video.encoder_speed";
/// The encoder that the admin selected ([`Mode`]).
pub const KEY_MODE: &str = "video.encoder_mode";

/// Which encoder the admin wants.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Mode {
    /// Nothing is selected: `[video] encoder` of the config file.
    #[default]
    Config,
    Auto,
    /// Only on the processor.
    Software,
    /// This GStreamer element.
    Element(String),
}

impl Mode {
    /// `None`: not a value of the setting. An element must have the name of an encoder
    /// that TapKVM drives, so nothing else reaches the command line.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "" => Self::Config,
            "auto" => Self::Auto,
            "software" => Self::Software,
            e => {
                pipeline::encoder_of(e)?;
                Self::Element(e.into())
            }
        })
    }

    pub fn load(db: &crate::db::Db) -> Self {
        db.setting(KEY_MODE).ok().flatten().and_then(|v| Self::parse(&v)).unwrap_or_default()
    }
}

const SOFTWARE: [Encoder; 2] = [Encoder::X264, Encoder::OpenH264];

const HUC: &str = "The driver offers only a constant quality for this encoder, so TapKVM cannot set a bitrate. On Intel graphics the HuC firmware is probably not loaded: install the firmware package of the distribution and start the kernel with i915.enable_guc=2.";

/// An encoder that GStreamer has here.
#[derive(Debug, Clone)]
struct Row {
    candidate: Candidate,
    /// The name of the element, with the GPU ("VA-API H.264 Encoder in …").
    name: String,
    node: Option<String>,
    /// The options that TapKVM needs are there.
    usable: bool,
    /// `None`: not tested yet.
    result: Option<Result<(), String>>,
}

impl Row {
    /// `inspect`: what `gst-inspect-1.0` prints about the element with this VA driver.
    fn new(encoder: Encoder, element: String, va_driver: Option<&str>, inspect: &str) -> Self {
        let va = matches!(encoder, Encoder::Va | Encoder::VaLp);
        let long = inspect.lines().find_map(|l| l.trim().strip_prefix("Long-name")).unwrap_or_default().trim();
        let rate = if va { pipeline::va_rate(inspect) } else { Some(Default::default()) };
        Self {
            name: if long.is_empty() { element.clone() } else { long.chars().filter(|c| !c.is_control()).take(120).collect() },
            node: if va { default_of(inspect, "device-path ") } else { None },
            candidate: Candidate {
                encoder,
                element,
                va_rate: rate.unwrap_or_default(),
                va_baseline: va && pipeline::va_baseline(inspect),
                va_driver: va_driver.map(String::from),
            },
            usable: rate.is_some(),
            result: None,
        }
    }
}

#[derive(Default)]
struct State {
    rows: Vec<Row>,
    /// The rows from before "Test again", each one until its new result is there.
    old: Vec<Row>,
    /// The kinds that GStreamer was asked for.
    looked: Vec<Encoder>,
    selected: Option<Candidate>,
    configured: Option<Encoder>,
    mode: Mode,
    /// Why the encoder that the admin selected is not in use.
    instead: Option<String>,
    missing: Vec<gpu::Missing>,
    /// The graphics chips that the log has.
    chips: Vec<String>,
    versions: String,
    /// The last ones, so that going back to an encoder needs no new measurement.
    speeds: Vec<Speed>,
    /// The last measurement was not complete.
    later: Option<Later>,
    #[cfg(test)]
    pretend: Option<Speed>,
}

impl State {
    /// What the page shows: each new result, and the old ones that have none yet.
    fn shown(&self) -> Vec<&Row> {
        let new = |r: &&Row| r.result.is_some() || !self.old.iter().any(|o| o.candidate.element == r.candidate.element);
        let done = |o: &Row| {
            let now = self.rows.iter().find(|r| r.candidate.element == o.candidate.element);
            now.map_or(self.looked.contains(&o.candidate.encoder), |r| r.result.is_some())
        };
        self.rows.iter().filter(new).chain(self.old.iter().filter(|o| !done(o))).collect()
    }
}

/// When the sizes that failed are measured again.
struct Later {
    key: String,
    since: tokio::time::Instant,
    wait: Duration,
}

/// The first wait after a measurement that failed. The next one is twice as long.
const RETRY_FIRST: Duration = Duration::from_secs(600);
const RETRY_MAX: Duration = Duration::from_secs(24 * 3600);

pub struct Encoders {
    /// `/`, or a tree that stands in for it.
    root: PathBuf,
    /// Measure the speed, and look for more than one GPU.
    pc: bool,
    /// `LIBVA_DRIVER_NAME` of this process.
    va_driver: Option<String>,
    trial_limit: Duration,
    /// The pause before a hardware encoder that failed at the start gets its second test.
    again_after: Duration,
    state: Mutex<State>,
    /// Held during each encode.
    busy: Arc<tokio::sync::Mutex<()>>,
    /// How many wait for `busy` because the encoder changes. A measurement ends for them.
    urgent: tokio::sync::watch::Sender<u32>,
}

/// For tests: a machine without `/sys` and without the variable.
impl Default for Encoders {
    fn default() -> Self {
        Self {
            root: "/nonexistent".into(),
            pc: true,
            va_driver: None,
            trial_limit: trial::TRIAL_LIMIT,
            again_after: Duration::ZERO,
            state: Default::default(),
            busy: Default::default(),
            urgent: Default::default(),
        }
    }
}

/// The lists of `gst-inspect-1.0`, read at most once for each environment.
#[derive(Default)]
struct Lists(Vec<(Option<String>, String)>);

impl Lists {
    async fn get(&mut self, cfg: &Config, va_driver: Option<&str>) -> &str {
        let at = match self.0.iter().position(|(d, _)| d.as_deref() == va_driver) {
            Some(i) => i,
            None => {
                self.0.push((va_driver.map(String::from), pipeline::inspect(cfg, &[], va_driver).await.unwrap_or_default()));
                self.0.len() - 1
            }
        };
        &self.0[at].1
    }
}

/// The value after `Default:` of a property, without its quotes.
fn default_of(inspect: &str, property: &str) -> Option<String> {
    let mut lines = inspect.lines().skip_while(|l| !l.trim_start().starts_with(property));
    let text = lines.by_ref().take_while(|l| !l.trim().is_empty()).find_map(|l| l.split_once("Default: ").map(|(_, v)| v))?;
    Some(text.trim().trim_matches('"').to_string()).filter(|t| t.starts_with("/dev/dri/"))
}

impl Encoders {
    pub fn real() -> Self {
        Self {
            root: "/".into(),
            pc: cfg!(target_arch = "x86_64"),
            va_driver: std::env::var(VA_DRIVER_VAR).ok().filter(|v| !v.is_empty()),
            again_after: Duration::from_secs(1),
            ..Default::default()
        }
    }

    /// Is this a PC, and not an ARM board?
    pub fn is_pc(&self) -> bool {
        self.pc
    }

    /// The elements for `e` that GStreamer has, the first GPU first.
    async fn find(&self, cfg: &Config, e: Encoder, lists: &mut Lists) -> Vec<Row> {
        let va = matches!(e, Encoder::Va | Encoder::VaLp);
        // Each GPU with its own driver. If that finds nothing, the driver of the variable.
        // `works` has the other case: the element is there, but it does not encode.
        let mut drivers = vec![None];
        drivers.extend(self.va_driver.as_deref().filter(|_| va).map(Some));
        for d in drivers {
            let mut names = vec![];
            if pipeline::inspect(cfg, &["--exists", e.element()], d).await.is_some() {
                names.push(e.element().to_string());
            }
            if self.pc && matches!(e, Encoder::Nvenc | Encoder::Va | Encoder::VaLp | Encoder::Qsv) {
                names.extend(pipeline::more_elements(lists.get(cfg, d).await, e));
            }
            let mut rows = vec![];
            for element in names {
                let text = if self.pc || va { pipeline::inspect(cfg, &[&element], d).await.unwrap_or_default() } else { String::new() };
                rows.push(Row::new(e, element, d, &text));
            }
            if !rows.is_empty() {
                return rows;
            }
        }
        vec![]
    }

    /// The rows of `e`, looked up the first time.
    async fn rows_of(&self, cfg: &Config, e: Encoder, lists: &mut Lists) -> Vec<Row> {
        if !self.state.lock().unwrap().looked.contains(&e) {
            let rows = self.find(cfg, e, lists).await;
            let mut s = self.state.lock().unwrap();
            if !s.looked.contains(&e) {
                s.looked.push(e);
                s.rows.extend(rows);
            }
        }
        self.state.lock().unwrap().rows.iter().filter(|r| r.candidate.encoder == e).cloned().collect()
    }

    fn note(&self, element: &str, result: Result<(), String>) {
        if let Some(r) = self.state.lock().unwrap().rows.iter_mut().find(|r| r.candidate.element == element) {
            r.result = Some(result);
        }
    }

    /// Does this row work? Tested the first time, `tries` times if it fails. A VA encoder
    /// that fails with the driver of its GPU is tested again with the one of the variable:
    /// the admin can have set it for that reason. The candidate then has that driver.
    async fn works(&self, cfg: &Config, r: &Row, tries: u32) -> Option<Candidate> {
        if let Some(known) = &r.result {
            return known.is_ok().then(|| r.candidate.clone());
        }
        let mut row = r.clone();
        let mut result = self.test(cfg, &mut row, tries).await;
        if let Err(why) = &mut result
            && let Some(mut other) = self.with_the_variable(cfg, r).await
        {
            match self.test(cfg, &mut other, tries).await {
                Ok(()) => (row, result) = (other, Ok(())),
                Err(_) => {
                    *why += &format!(" (the same with {VA_DRIVER_VAR}={})", short(other.candidate.va_driver.as_deref().unwrap_or_default()))
                }
            }
        }
        if let Err(why) = &result {
            warn!("encoder {} does not work here: {why}", r.candidate.element);
        }
        let works = result.is_ok().then(|| row.candidate.clone());
        row.result = Some(result);
        self.replace(row);
        works
    }

    /// The same element with the driver of the variable, if it is there with that one.
    async fn with_the_variable(&self, cfg: &Config, r: &Row) -> Option<Row> {
        let c = &r.candidate;
        let d = self.va_driver.as_deref().filter(|_| c.va_driver.is_none() && matches!(c.encoder, Encoder::Va | Encoder::VaLp))?;
        let text = pipeline::inspect(cfg, &[&c.element], Some(d)).await?;
        Some(Row::new(c.encoder, c.element.clone(), Some(d), &text))
    }

    /// A VA driver can offer Constrained Baseline and then refuse it. It gets one test more
    /// with the text of 1.5.1, and `r` then has this text. If that works, one last test with
    /// the profile: a device that was busy for a moment says nothing about the profile.
    async fn test(&self, cfg: &Config, r: &mut Row, tries: u32) -> Result<(), String> {
        if !r.usable {
            return Err(HUC.into());
        }
        let start = std::time::Instant::now();
        let mut result = trial::trial(cfg, &r.candidate, self.trial_limit, self.pc).await;
        for _ in 1..tries {
            // An encoder that hangs costs the time only once.
            if result.is_ok() || start.elapsed() >= self.trial_limit {
                break;
            }
            tokio::time::sleep(self.again_after).await;
            result = trial::trial(cfg, &r.candidate, self.trial_limit, self.pc).await;
        }
        if result.is_err() && self.pc && r.candidate.va_baseline && start.elapsed() < self.trial_limit {
            let with = r.candidate.clone();
            r.candidate.va_baseline = false;
            result = trial::trial(cfg, &r.candidate, self.trial_limit, self.pc).await;
            if result.is_ok() {
                match trial::trial(cfg, &with, self.trial_limit, self.pc).await {
                    Ok(()) => r.candidate = with,
                    Err(why) => warn!(
                        "encoder {} works only without the profile Constrained Baseline: {why}. Apps before 1.6.0 lose pictures of this stream",
                        with.element
                    ),
                }
            }
        }
        result
    }

    /// Keep what a test found about an element.
    fn replace(&self, row: Row) {
        if let Some(r) = self.state.lock().unwrap().rows.iter_mut().find(|r| r.candidate.element == row.candidate.element) {
            *r = row;
        }
    }

    pub(crate) fn select(&self, c: Candidate) -> Candidate {
        self.state.lock().unwrap().selected = Some(c.clone());
        c
    }

    pub fn selected(&self) -> Option<Candidate> {
        self.state.lock().unwrap().selected.clone()
    }

    /// The turn to test for a change of the encoder. A measurement makes way for it.
    async fn turn(&self) -> tokio::sync::MutexGuard<'_, ()> {
        struct Waits<'a>(&'a tokio::sync::watch::Sender<u32>);
        impl Drop for Waits<'_> {
            fn drop(&mut self) {
                self.0.send_modify(|n| *n -= 1);
            }
        }
        self.urgent.send_modify(|n| *n += 1);
        let _waits = Waits(&self.urgent);
        self.busy.lock().await
    }

    /// Until a change of the encoder needs the turn.
    async fn change_waits(&self) {
        // The sender lives as long as `self`.
        let _ = self.urgent.subscribe().wait_for(|n| *n > 0).await;
    }

    /// The encoder for this machine: the one of the config file, else the first that works.
    pub async fn choose(&self, cfg: &Config) -> Candidate {
        let _one = self.turn().await;
        let c = self.choose_now(cfg, 2).await;
        if self.pc && !self.state.lock().unwrap().speeds.is_empty() {
            self.read_versions(cfg).await;
        }
        c
    }

    async fn choose_now(&self, cfg: &Config, tries: u32) -> Candidate {
        let mut lists = Lists::default();
        let mode = self.state.lock().unwrap().mode.clone();
        let wanted: Vec<Encoder> = match &mode {
            Mode::Software => SOFTWARE.into(),
            Mode::Element(n) => pipeline::encoder_of(n).into_iter().collect(),
            _ => vec![],
        };
        let mut why = None;
        for e in wanted {
            for r in self.rows_of(cfg, e, &mut lists).await {
                if matches!(&mode, Mode::Element(n) if *n != r.candidate.element) {
                    continue;
                }
                if let Some(c) = self.works(cfg, &r, if e.is_hardware() { tries } else { 1 }).await {
                    self.state.lock().unwrap().instead = None;
                    return self.select(c);
                }
                why = Some("it does not work now. The table shows the reason");
            }
        }
        let instead = match &mode {
            Mode::Software => Some(format!("Software only is selected, but {}.", why.unwrap_or("no software encoder is installed"))),
            Mode::Element(n) => Some(format!("{n} is selected, but {}.", why.unwrap_or("this computer does not have it now"))),
            _ => None,
        };
        if let Some(t) = &instead {
            warn!("{t} TapKVM selects the encoder automatically");
        }
        let configured = if mode == Mode::Config { Encoder::parse(&cfg.video.encoder) } else { None };
        {
            let mut s = self.state.lock().unwrap();
            (s.configured, s.instead) = (configured, instead);
        }
        if let Some(e) = configured {
            // The admin knows it better: used without a test. The page shows the test later.
            let rows = self.rows_of(cfg, e, &mut lists).await;
            if matches!(e, Encoder::Va | Encoder::VaLp) && (self.va_driver.is_some() || rows.iter().any(|r| r.candidate.va_baseline)) {
                // Only a test tells which driver it needs, and if it takes the profile.
                for r in &rows {
                    if let Some(c) = self.works(cfg, r, tries).await {
                        return self.select(c);
                    }
                }
            }
            let rows = self.rows_of(cfg, e, &mut lists).await;
            return self.select(rows.into_iter().map(|r| r.candidate).next().unwrap_or_else(|| e.into()));
        }
        for e in pipeline::auto_order() {
            for r in self.rows_of(cfg, e, &mut lists).await {
                if let Some(c) = self.works(cfg, &r, if e.is_hardware() { tries } else { 1 }).await {
                    return self.select(c);
                }
            }
        }
        // Nothing works, so the test itself can be wrong here. The first one gets its chance.
        let first = self.state.lock().unwrap().rows.iter().find(|r| r.usable).map(|r| r.candidate.clone());
        match &first {
            Some(c) => error!("no H.264 encoder passed its test. Trying {} anyway", c.element),
            None => error!("no H.264 encoder found (install gstreamer1.0-plugins-good/ugly/bad). Trying x264enc anyway"),
        }
        self.select(first.unwrap_or_else(|| Encoder::X264.into()))
    }

    /// The encoder in use gave up. The next one that works, hardware first. `None`: there is no other.
    pub async fn fall_back(&self, cfg: &Config, failed: &Candidate, why: &str) -> Option<Candidate> {
        let _one = self.turn().await;
        let mut lists = Lists::default();
        self.rows_of(cfg, failed.encoder, &mut lists).await;
        self.note(
            &failed.element,
            Err(format!("it stopped working while the server used it: {}", why.chars().take(300).collect::<String>())),
        );
        {
            let mut s = self.state.lock().unwrap();
            if matches!(s.mode, Mode::Element(_)) {
                s.instead = Some(format!("{} is selected, but it stopped working. The table shows the reason.", failed.element));
            }
        }
        for e in pipeline::auto_order() {
            for r in self.rows_of(cfg, e, &mut lists).await {
                if r.candidate != *failed
                    && let Some(c) = self.works(cfg, &r, 1).await
                {
                    return Some(self.select(c));
                }
            }
        }
        // As before 1.6.0: a software encoder, also if its test failed.
        let rows = self.state.lock().unwrap().rows.clone();
        let sw = rows.into_iter().map(|r| r.candidate).find(|c| !c.encoder.is_hardware() && c != failed)?;
        Some(self.select(sw))
    }

    /// The encoder for the selected mode, if the tests that are done already decide it.
    fn known(&self) -> Option<Candidate> {
        let s = self.state.lock().unwrap();
        let order = match &s.mode {
            Mode::Config => return None,
            Mode::Auto => pipeline::auto_order(),
            Mode::Software => SOFTWARE.into(),
            Mode::Element(n) => pipeline::encoder_of(n).into_iter().collect(),
        };
        for e in order {
            if !s.looked.contains(&e) {
                return None;
            }
            for r in s.rows.iter().filter(|r| r.candidate.encoder == e) {
                match &r.result {
                    _ if matches!(&s.mode, Mode::Element(n) if *n != r.candidate.element) => {}
                    None => return None,
                    Some(Ok(())) => return Some(r.candidate.clone()),
                    Some(Err(_)) => {}
                }
            }
        }
        None
    }

    /// Can the admin select this? `Err`: why not.
    pub async fn check_mode(&self, cfg: &Config, value: &str) -> Result<(), String> {
        match Mode::parse(value).ok_or("encoder_mode: auto, software, or an encoder that works on this computer")? {
            Mode::Config | Mode::Auto => Ok(()),
            Mode::Software => {
                for e in SOFTWARE {
                    if self.rows_of(cfg, e, &mut Lists::default()).await.iter().any(|r| !matches!(r.result, Some(Err(_)))) {
                        return Ok(());
                    }
                }
                let manager = crate::distro::current().map_or("", |o| o.system.package_manager.as_str());
                Err(format!(
                    "There is no software encoder that works on this computer. Install {}, then press Test again on System → Hardware.",
                    gpu::package(manager, "x264")
                ))
            }
            Mode::Element(n) => {
                let s = self.state.lock().unwrap();
                let looked = pipeline::encoder_of(&n).is_some_and(|e| s.looked.contains(&e));
                match s.shown().into_iter().find(|r| r.candidate.element == n).map(|r| &r.result) {
                    Some(Some(Ok(()))) => Ok(()),
                    Some(Some(Err(why))) => Err(format!("{n} does not work on this computer: {why}")),
                    None if looked => Err(format!("This computer does not have the encoder {n}. System → Hardware shows the encoders")),
                    _ => Err(format!("{n} is not tested yet. Try again in a minute")),
                }
            }
        }
    }

    /// The encoders that work, for the list on the settings page: (element, name).
    pub fn working(&self) -> Vec<(String, String)> {
        let s = self.state.lock().unwrap();
        s.shown().iter().filter(|r| r.result == Some(Ok(()))).map(|r| (r.candidate.element.clone(), r.name.clone())).collect()
    }

    /// Is there a result for each encoder? If not, the list on the page is not complete.
    pub fn is_complete(&self) -> bool {
        let s = self.state.lock().unwrap();
        pipeline::auto_order().iter().all(|e| s.looked.contains(e)) && s.rows.iter().all(|r| r.result.is_some())
    }

    /// Why the selected encoder is not in use.
    pub fn instead(&self) -> Option<String> {
        self.state.lock().unwrap().instead.clone()
    }

    /// Does a test or a measurement run now?
    pub fn testing(&self) -> bool {
        self.busy.try_lock().is_err()
    }

    /// What the last run saved, before [`Encoders::choose`]: the first picture then has the
    /// right size already.
    pub fn load(&self, db: &crate::db::Db) {
        let speeds = db.setting(KEY_SPEED).ok().flatten().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let mut s = self.state.lock().unwrap();
        (s.mode, s.speeds) = (Mode::load(db), speeds);
    }

    /// The versions of the drivers and of GStreamer, for [`Encoders::speed_key`].
    async fn read_versions(&self, cfg: &Config) -> gpu::Facts {
        let root = self.root.clone();
        let facts = tokio::task::spawn_blocking(move || gpu::Facts::read(&root)).await.unwrap_or_default();
        let gst = pipeline::inspect(cfg, &["--version"], None).await.unwrap_or_default();
        self.state.lock().unwrap().versions = format!("{}; {}", facts.versions, gst.lines().next().unwrap_or_default());
        facts
    }

    /// Test what is not tested yet, and say what is missing.
    async fn rest(&self, cfg: &Config) {
        let mut lists = Lists::default();
        let configured = self.state.lock().unwrap().configured;
        for e in configured.into_iter().chain(pipeline::auto_order()) {
            for r in self.rows_of(cfg, e, &mut lists).await {
                self.works(cfg, &r, 1).await;
            }
        }
        let facts = self.read_versions(cfg).await;
        let mut plugins = vec![];
        for p in ["nvcodec", "va"] {
            if pipeline::inspect(cfg, &[p], None).await.is_some() {
                plugins.push(p);
            }
        }
        let mut s = self.state.lock().unwrap();
        let encoders: Vec<Encoder> = s.rows.iter().map(|r| r.candidate.encoder).collect();
        let nodes: Vec<String> = s.rows.iter().filter_map(|r| r.node.clone()).collect();
        let found = gpu::Found {
            encoders: &encoders,
            nodes: &nodes,
            plugin: &|p| plugins.contains(&p),
            packages: crate::distro::current().map_or("", |o| o.system.package_manager.as_str()),
        };
        let missing = gpu::missing(&facts, &found, self.pc);
        // For the log: once, and again after a change.
        let chips: Vec<String> = facts.gpus.iter().map(gpu::Gpu::for_log).collect();
        if s.chips != chips || s.missing != missing {
            chips.iter().for_each(|c| info!("graphics chip: {c}"));
            missing.iter().for_each(|m| info!("no video encoder in {}: {}", m.name, m.reason));
        }
        (s.chips, s.missing) = (chips, missing);
    }

    /// What a measurement of `c` belongs to: the hardware, the programs and the exact commands.
    fn speed_key(&self, c: &Candidate) -> String {
        use sha2::Digest;
        let mut h = sha2::Sha256::new();
        h.update(&self.state.lock().unwrap().versions);
        h.update(format!("{:?}", c.va_driver));
        for (level, frames) in trial::SPEED_LEVELS {
            h.update(trial::speed_args(c, level, frames).join(" "));
        }
        hex::encode(h.finalize())
    }

    /// The selected encoder, if its speed decides the limit.
    fn to_measure(&self) -> Option<Candidate> {
        self.selected()
            .filter(|c| self.pc && !matches!(c.encoder, Encoder::V4l2 | Encoder::ImxVpu | Encoder::Vulkan | Encoder::VtEnc | Encoder::Mf))
    }

    /// The encoder whose speed is not known yet. `None`: nothing to measure now.
    fn unmeasured(&self) -> Option<Candidate> {
        self.to_measure().filter(|c| {
            let key = self.speed_key(c);
            let waits = |l: &Later| l.key == key && l.since.elapsed() < l.wait;
            !self.speed_of(c).is_some_and(|s| s.is_complete()) && !self.state.lock().unwrap().later.as_ref().is_some_and(waits)
        })
    }

    fn speed_of(&self, c: &Candidate) -> Option<Speed> {
        #[cfg(test)]
        if let Some(s) = self.state.lock().unwrap().pretend.clone() {
            return Some(s);
        }
        let key = self.speed_key(c);
        self.state.lock().unwrap().speeds.iter().find(|s| s.key == key).cloned()
    }

    /// Tests: every encoder of this PC has this speed.
    #[cfg(test)]
    pub fn pretend_speed(&self, fps: u32) {
        self.state.lock().unwrap().pretend = Some(Speed { p1080: fps, p1440: fps, p2160: fps, ..Default::default() });
    }

    /// Measure `c`: each size (`all`), or those that are not known. It ends early with `stop`.
    /// A size that fails keeps what is known about it. One that is known keeps the better
    /// result: another program that uses the computer now does not make the encoder slower.
    /// The speeds to save, if one is new.
    async fn measure(&self, cfg: &Config, c: &Candidate, all: bool, stop: impl Future<Output = ()>) -> Option<Vec<Speed>> {
        let key = self.speed_key(c);
        let known = self.state.lock().unwrap().speeds.iter().find(|s| s.key == key).cloned();
        let mut s = known.unwrap_or_else(|| Speed { key: key.clone(), ..Default::default() });
        let (mut new, mut failed) = (false, false);
        let mut stop = std::pin::pin!(stop);
        for (size, (level, frames)) in [&mut s.p1080, &mut s.p1440, &mut s.p2160].into_iter().zip(trial::SPEED_LEVELS) {
            if !all && *size > 0 {
                continue;
            }
            let fps = tokio::select! {
                biased;
                () = &mut stop => {
                    info!("the measurement of {} makes way", c.element);
                    break;
                }
                fps = trial::speed(cfg, c, level, frames, trial::SPEED_LIMIT) => fps,
            };
            match fps.filter(|f| *f > 0) {
                Some(f) => (*size, new) = (f.max(*size), true),
                None => failed = true,
            }
        }
        let mut state = self.state.lock().unwrap();
        if failed {
            let before = state.later.take().filter(|l| l.key == key).map(|l| l.wait * 2);
            let wait = before.unwrap_or(RETRY_FIRST).min(RETRY_MAX);
            info!("the measurement of {} is not complete. The next try is in {} min at the earliest", c.element, wait.as_secs() / 60);
            state.later = Some(Later { key: key.clone(), since: tokio::time::Instant::now(), wait });
        } else if s.is_complete() {
            state.later = None;
        }
        if !new {
            return None;
        }
        info!("encoder {}: {} frames a second in 1080p, {} in 1440p, {} in 4K (0: not known)", c.element, s.p1080, s.p1440, s.p2160);
        s.at = crate::db::unix_now();
        state.speeds.retain(|old| old.key != key);
        state.speeds.insert(0, s);
        state.speeds.truncate(8);
        Some(state.speeds.clone())
    }

    /// What the selected encoder can do with this capture backend. It changes when the
    /// encoder does, and when the measurement ends.
    pub fn limit(&self, backend: Backend) -> EncoderLimit {
        match self.selected() {
            Some(c) => self.limit_of(backend, &c),
            None => EncoderLimit::basic("no encoder is selected yet"),
        }
    }

    pub fn limit_of(&self, backend: Backend, c: &Candidate) -> EncoderLimit {
        let speed = self.speed_of(c);
        let board_fps_1080 = crate::board::current().video.max_fps_1080;
        encoder_limit(backend, c.encoder, &Machine { pc: self.pc, board_fps_1080, speed: speed.as_ref() })
    }

    /// Can this encoder make both streams at the same time? `Err`: why not.
    pub fn second_room(&self, c: &Candidate, mode: SecondStream, main: Level, light: Level) -> Result<(), String> {
        let speed = self.speed_of(c);
        let board = crate::board::current().video.second_stream;
        second::room(mode, c.encoder, &second::Room { pc: self.pc, board, speed: speed.as_ref() }, main, light)
    }

    /// Can the admin select this value of `video.second_stream`? `On` must be possible for
    /// 1080p30 at least. Above that, TapKVM uses it only where there is room.
    pub fn check_second(&self, value: &str) -> Result<(), String> {
        let mode = SecondStream::parse(value);
        if mode != SecondStream::On {
            return Ok(());
        }
        let c = self.selected().ok_or("The encoder is not selected yet. Try again in a minute")?;
        let main = Level { width: 1920, height: 1080, fps: 30, bitrate_kbps: 6000 };
        self.second_room(&c, mode, main, second::LIGHT_MAX).map_err(|why| format!("The second stream is not possible: {why}"))
    }

    /// The right to test. `None`: a test runs already.
    pub fn try_start(&self) -> Option<OwnedMutexGuard<()>> {
        self.busy.clone().try_lock_owned().ok()
    }

    /// Everything again, for the button on the admin page. `in_use`: this encoder makes
    /// the picture now, which proves more than a test, and a small board has only one.
    async fn again(&self, cfg: &Config, in_use: Option<&Candidate>) {
        {
            let mut s = self.state.lock().unwrap();
            s.old = std::mem::take(&mut s.rows);
            s.looked.clear();
        }
        if let Some(c) = in_use {
            self.rows_of(cfg, c.encoder, &mut Lists::default()).await;
            // With the driver that it uses now.
            if let Some(r) = self.state.lock().unwrap().rows.iter_mut().find(|r| r.candidate.element == c.element) {
                (r.candidate, r.result) = (c.clone(), Some(Ok(())));
            }
        }
        self.choose_now(cfg, 1).await;
        self.rest(cfg).await;
        self.state.lock().unwrap().old.clear();
    }

    pub fn json(&self, backend: Backend) -> Value {
        let testing = self.testing();
        let limit = self.limit(backend);
        let speed = self.selected().and_then(|c| self.speed_of(&c));
        let s = self.state.lock().unwrap();
        let order = pipeline::auto_order();
        let mut rows = s.shown();
        rows.sort_by_key(|r| order.iter().position(|e| *e == r.candidate.encoder).unwrap_or(usize::MAX));
        let list: Vec<Value> = rows
            .iter()
            .map(|r| {
                json!({
                    "kind": r.candidate.encoder.as_str(),
                    "element": r.candidate.element,
                    "name": r.name,
                    "device": r.node,
                    "hardware": r.candidate.encoder.is_hardware(),
                    "state": match &r.result { None => "untested", Some(Ok(())) => "works", Some(Err(_)) => "failed" },
                    "reason": r.result.as_ref().and_then(|x| x.as_ref().err()),
                    "selected": s.selected.as_ref() == Some(&r.candidate),
                })
            })
            .collect();
        let mut notes = vec![];
        if let Some(v) = &self.va_driver {
            let used: Vec<&str> = s.rows.iter().filter(|r| r.candidate.va_driver.is_some()).map(|r| r.candidate.element.as_str()).collect();
            notes.push(if !used.is_empty() {
                format!(
                    "{VA_DRIVER_VAR}={} is set for the server. TapKVM uses it for {}, because this does not work without it.",
                    short(v),
                    used.join(", ")
                )
            } else {
                format!(
                    "{VA_DRIVER_VAR}={} is set for the server. This variable can hide a GPU, so TapKVM does not use it for its encoders.",
                    short(v)
                )
            });
        }
        if let Some(t) = &s.instead {
            notes.push(format!("{t} TapKVM selects the encoder automatically."));
        }
        if let Some(e) = s.configured {
            notes.push(format!("The config file selects the encoder {}. TapKVM uses it, also if its test fails.", e.as_str()));
        }
        let fps = |n: u32| (n > 0).then_some(n);
        json!({
            "encoders": list,
            "missing": s.missing,
            "notes": notes,
            "testing": testing,
            "speed": speed.map(|s| json!({ "p1080": fps(s.p1080), "p1440": fps(s.p1440), "p2160": fps(s.p2160), "at": s.at })),
            "limit": limit,
        })
    }
}

fn short(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).take(40).collect()
}

fn save(app: &App, s: &[Speed]) {
    if let Err(e) = serde_json::to_string(s).map_err(anyhow::Error::from).and_then(|t| app.db.set_setting(KEY_SPEED, &t)) {
        warn!("cannot save the speed of the encoder: {e:#}");
    }
}

fn tell_capabilities(app: &App) {
    let s = app.encoders.state.lock().unwrap();
    let there = s.selected.as_ref().filter(|c| s.rows.iter().any(|r| r.candidate == **c));
    if let Some(c) = there {
        app.caps.note_encoder(&c.element);
    }
}

/// Test everything again (the button "Test again"), with the guard of [`Encoders::try_start`].
/// The video starts again only if another encoder is the best one now, or its limit is
/// another one. Until a new result replaces it, the old speed stays: the video can start
/// again during the measurement, and it must not become smaller then.
pub async fn test_again(app: Arc<App>, one: OwnedMutexGuard<()>) {
    let e = &app.encoders;
    let before = e.selected();
    let locked = app.hub.status().input == tapkvm_proto::InputState::Locked;
    e.again(&app.cfg, before.as_ref().filter(|_| locked)).await;
    let now = e.selected();
    let to_measure = e.to_measure();
    if let Some(c) = &to_measure
        && let Some(s) = e.measure(&app.cfg, c, true, e.change_waits()).await
    {
        save(&app, &s);
    }
    drop(one);
    tell_capabilities(&app);
    // Always: the ladder can be from the time between two results. The supervisor compares it.
    if to_measure.is_some() {
        let _ = app.sup_tx.send(SupervisorCmd::ApplyQuality).await;
    }
    if now != before {
        info!("the encoder is now {}", now.map(|c| c.element).unwrap_or_default());
        let _ = app.sup_tx.send(SupervisorCmd::Restart).await;
    }
}

/// The admin selected another encoder. It takes over at once if the tests are done, else
/// after them. The video starts again only if the encoder changes.
pub async fn follow_mode(app: Arc<App>) {
    let e = &app.encoders;
    let mut before = e.selected();
    e.state.lock().unwrap().mode = Mode::load(&app.db);
    if let Some(c) = e.known() {
        e.state.lock().unwrap().instead = None;
        if before.as_ref() != Some(&c) {
            before = Some(e.select(c));
            let _ = app.sup_tx.send(SupervisorCmd::Restart).await;
        }
    }
    let (last, now) = {
        let _one = e.turn().await;
        // A test that began before the change can have selected the old one again.
        (e.selected(), e.choose_now(&app.cfg, 1).await)
    };
    tell_capabilities(&app);
    if before.as_ref() != Some(&now) || last.as_ref() != Some(&now) {
        let _ = app.sup_tx.send(SupervisorCmd::Restart).await;
    }
}

/// Measure the selected encoder, if that is not done and nobody watches. It ends when
/// somebody comes, or when the encoder changes.
async fn measure_when_idle(app: &App) {
    let e = &app.encoders;
    let next = || if app.hub.viewer_count() == 0 { e.unmeasured() } else { None };
    if next().is_none() {
        return;
    }
    let one = e.busy.lock().await;
    let mut viewers = app.hub.watch_viewers();
    // The wait can be long.
    let Some(c) = next() else { return };
    let stop = async {
        tokio::select! {
            _ = viewers.wait_for(|n| *n > 0) => {}
            () = e.change_waits() => {}
        }
    };
    let new = e.measure(&app.cfg, &c, false, stop).await;
    if let Some(s) = &new {
        save(app, s);
    }
    drop(one);
    if new.is_some() {
        let _ = app.sup_tx.send(SupervisorCmd::ApplyQuality).await;
    }
}

/// Background: test the encoders that the start did not need, then measure the selected
/// one on a PC while nobody watches. Also after a change of the encoder.
pub async fn run(app: Arc<App>) {
    // The picture first.
    run_with(app, Duration::from_secs(5), Duration::from_secs(30)).await;
}

/// [`run`] with its waits: before the tests, and between two looks for something to measure.
async fn run_with(app: Arc<App>, first: Duration, every: Duration) {
    let e = &app.encoders;
    tokio::time::sleep(first).await;
    while e.selected().is_none() {
        tokio::time::sleep(every.min(Duration::from_secs(1))).await;
    }
    {
        let _one = e.busy.lock().await;
        e.rest(&app.cfg).await;
    }
    tell_capabilities(&app);
    if !e.pc {
        return;
    }
    loop {
        measure_when_idle(&app).await;
        tokio::time::sleep(every).await;
    }
}

#[cfg(all(test, unix))]
#[path = "tests/encoders.rs"]
mod tests;
