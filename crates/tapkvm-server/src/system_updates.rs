//! System updates (D197): what the server and the root helper say to each
//! other about a run of the package manager. The run itself is in
//! `netd_packages.rs` and `netd_package_run.rs`.

use serde::{Deserialize, Serialize};

/// How a run stands, or how it ended.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    #[default]
    Running,
    Done,
    /// A step failed. The next run repairs what is half done.
    Failed,
    /// Another program held the package manager's lock for the whole wait.
    Busy,
    /// Checked after the lists were fresh, and not installed: too little free
    /// space, another distribution release, a package that TapKVM needs.
    Refused,
    /// The system went down, or someone stopped the run. The next run repairs it.
    Interrupted,
}

/// The fixed steps, in their order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    #[default]
    Start,
    /// Waiting for another program that uses the package manager.
    Lock,
    Repair,
    Lists,
    Install,
    Autoremove,
    Clean,
    Finish,
}

pub const LOCK_SECS: i64 = 15 * 60;
pub const LISTS_SECS: i64 = 30 * 60;
pub const INSTALL_SECS: i64 = 3 * 3600;

impl Step {
    /// After this long, a step is reported as "still running". Nothing is
    /// stopped: a package manager killed in its work leaves a broken system.
    pub fn limit_secs(self) -> i64 {
        match self {
            Step::Start | Step::Lock | Step::Finish => LOCK_SECS + 60,
            Step::Lists | Step::Clean => LISTS_SECS,
            Step::Repair | Step::Install | Step::Autoremove => INSTALL_SECS,
        }
    }

    pub fn text(self) -> &'static str {
        match self {
            Step::Start => "starting",
            Step::Lock => "waiting for the package manager",
            Step::Repair => "repairing an interrupted installation",
            Step::Lists => "reading the package lists",
            Step::Install => "installing the updates",
            Step::Autoremove => "removing packages that nothing needs",
            Step::Clean => "deleting downloaded packages",
            Step::Finish => "finishing",
        }
    }
}

/// A package that the run changed. `old` missing: installed new. `new`
/// missing: removed. A kernel that stays beside the new one is only `new`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Change {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new: Option<String>,
}

/// Is a restart of the device needed, and why?
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestartNeed {
    pub needed: bool,
    #[serde(default)]
    pub reasons: Vec<String>,
}

/// One run, as the file on the disk has it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    /// When it started, Unix seconds: also the name of its log.
    pub id: i64,
    pub status: RunStatus,
    pub step: Step,
    /// When this step started, Unix seconds.
    pub step_since: i64,
    /// 0 while it runs, or when its end was not seen.
    #[serde(default)]
    pub finished: i64,
    /// The package manager: `apt`, `dnf` or `pacman`.
    pub pm: String,
    /// One sentence for the history.
    #[serde(default)]
    pub message: String,
    /// What did not work but did not stop the run.
    #[serde(default)]
    pub notes: Vec<String>,
    #[serde(default)]
    pub changes: Vec<Change>,
    /// Decided once, at the end of the run.
    #[serde(default)]
    pub restart: RestartNeed,
    /// The start of the system in which it ran.
    #[serde(default)]
    pub boot_id: String,
}

/// Why a run does not start now. This is not a run: the job tries again later.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refusal {
    /// `unsupported`, `running`, `tapkvm_update`, `restore`, `backup`,
    /// `helper_work`,
    /// `package_work`, `pm_busy`, `space` or `release`.
    pub code: String,
    pub text: String,
}

impl Refusal {
    pub fn new(code: &str, text: impl Into<String>) -> Self {
        Refusal { code: code.into(), text: text.into() }
    }
}

/// The answer to `system_updates_check` and `system_updates_start`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Start {
    /// The run that started (`None` for a check, or when refused).
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub refused: Option<Refusal>,
}

/// The answer to `system_updates_status`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Status {
    pub pm: String,
    /// Why this system has no such job (then the page offers no switch).
    #[serde(default)]
    pub unsupported: Option<String>,
    /// The run works now.
    pub running: bool,
    /// Its step takes longer than its limit: what the page and the history say.
    #[serde(default)]
    pub still_running: Option<String>,
    /// The last run, or the one that works now.
    #[serde(default)]
    pub run: Option<Run>,
}

/// The answer to `system_updates_log`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Log {
    pub id: i64,
    pub lines: Vec<String>,
    /// Only the last lines are here.
    pub truncated: bool,
    /// The runs whose log is still kept, newest first.
    pub runs: Vec<i64>,
}

/// What the system's own automatic updates install, from their effective settings.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    /// Security updates only.
    Security,
    /// Security updates, and other updates from the listed sources.
    More,
    /// All updates.
    All,
    /// They are only downloaded, or only reported.
    NotInstalled,
    #[default]
    Unknown,
}

/// The answer to `security_updates_status`: the system's own automatic updates
/// (unattended-upgrades or dnf-automatic). TapKVM only shows them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecurityUpdates {
    /// This system has them (not Arch).
    pub available: bool,
    pub on: bool,
    /// `unattended-upgrades`, `dnf-automatic` or "".
    pub program: String,
    pub scope: Scope,
    /// The sources that unattended-upgrades may install from.
    #[serde(default)]
    pub origins: Vec<String>,
    #[serde(default)]
    pub last_run: Option<i64>,
    /// `None`: not known. The record of dnf-automatic is lost at a restart.
    #[serde(default)]
    pub last_ok: Option<bool>,
    #[serde(default)]
    pub last_result: String,
    #[serde(default)]
    pub next_run: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The file on the disk and the answers outlive an update of TapKVM.
    #[test]
    fn the_names_on_the_wire_and_on_the_disk_are_stable() {
        let r = Run { id: 7, status: RunStatus::Interrupted, step: Step::Lists, pm: "apt".into(), ..Default::default() };
        let v = serde_json::to_value(&r).unwrap();
        assert_eq!((v["status"].as_str(), v["step"].as_str()), (Some("interrupted"), Some("lists")));
        let old = serde_json::json!({ "id": 7, "status": "done", "step": "finish", "step_since": 1, "pm": "dnf" });
        assert_eq!(serde_json::from_value::<Run>(old).unwrap().status, RunStatus::Done);
        assert_eq!(serde_json::to_value(Scope::NotInstalled).unwrap(), "not_installed");
    }

    #[test]
    fn slow_boards_get_time() {
        assert_eq!(Step::Lists.limit_secs(), 1800);
        assert_eq!(Step::Install.limit_secs(), 10_800);
        assert!(Step::Lock.limit_secs() > LOCK_SECS, "the run ends its wait itself");
    }
}
