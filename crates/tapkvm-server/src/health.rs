//! System health (DECISIONS.md D103): the root helper's disk and system probe
//! (`netd_health`) turned into verdicts, checked by an hourly job, shown on
//! System → Health, and warned about when something gets worse.
//!
//! A problem is logged as a warning (so it reaches alerts, D-alerts) only when
//! its status changes for the worse, not every hour while it persists.

use crate::app::App;
use serde_json::{Value, json};
use std::sync::Arc;
use tracing::{info, warn};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    Unknown,
    Warn,
    Fail,
}

pub struct Item {
    pub id: String,
    pub title: String,
    pub status: Status,
    pub detail: String,
}

fn item(id: impl Into<String>, title: impl Into<String>, status: Status, detail: impl Into<String>) -> Item {
    Item { id: id.into(), title: title.into(), status, detail: detail.into() }
}

/// Verdicts from a probe. Pure, so the thresholds are tested.
pub fn evaluate(p: &Value) -> Vec<Item> {
    use Status::*;
    let mut v = vec![];
    for d in p["disks"].as_array().cloned().unwrap_or_default() {
        let name = d["name"].as_str().unwrap_or("?");
        let title = format!("{} {} ({})", d["kind"].as_str().unwrap_or("disk"), name, d["model"].as_str().unwrap_or("unknown model"));
        let mut st = Ok;
        let mut why: Vec<String> = vec![];
        let mut worse = |s: Status, w: String| {
            st = st.max(s);
            why.push(w);
        };
        let wear = d["wear_used"].as_u64().or(d["smart"]["wear_used"].as_u64());
        match wear {
            Some(w) if w >= 90 => worse(Fail, format!("{w} % of its rated wear used: replace it soon")),
            Some(w) if w >= 80 => worse(Warn, format!("{w} % of its rated wear used")),
            _ => {}
        }
        match d["eol"].as_str() {
            Some("urgent") => worse(Fail, "eMMC reports 90 % of spare blocks used".into()),
            Some("warning") => worse(Warn, "eMMC reports 80 % of spare blocks used".into()),
            _ => {}
        }
        let s = &d["smart"];
        if s["passed"] == json!(false) {
            worse(Fail, "SMART says this disk is failing".into());
        }
        for (k, what) in [
            ("reallocated", "reallocated sectors"),
            ("pending", "sectors waiting to be reallocated"),
            ("uncorrectable", "uncorrectable sectors"),
            ("media_errors", "media errors"),
        ] {
            if let Some(n) = s[k].as_u64().filter(|n| *n > 0) {
                worse(Warn, format!("{n} {what}"));
            }
        }
        let io = d["io_errors"].as_u64().unwrap_or(0);
        if io >= 50 {
            worse(Fail, format!("{io} I/O errors in the kernel log since boot"));
        } else if io > 0 {
            worse(Warn, format!("{io} I/O error(s) in the kernel log since boot"));
        }
        if st == Ok {
            let mut good = vec![];
            if let Some(w) = wear {
                good.push(format!("{w} % wear"));
            }
            if s["passed"] == json!(true) {
                good.push("SMART passed".into());
            }
            if let Some(t) = s["temperature"].as_u64() {
                good.push(format!("{t} °C"));
            }
            if d["kind"] == "SD card" {
                good.push("no I/O errors (SD cards do not report wear)".into());
            } else if s.is_null() && d["kind"] != "eMMC" {
                st = Unknown;
                good.push("smartmontools is not installed: no SMART data".into());
            } else if s["available"] == json!(false) {
                good.push("no I/O errors, SMART not available through this adapter".into());
            }
            why = if good.is_empty() { vec!["no problems seen".into()] } else { good };
        }
        v.push(item(format!("disk:{name}"), title, st, why.join(". ")));
    }
    let ro: Vec<String> =
        p["readonly_mounts"].as_array().map(|a| a.iter().filter_map(|m| m.as_str().map(String::from)).collect()).unwrap_or_default();
    v.push(if ro.is_empty() {
        item("readonly", "File systems writable", Ok, "all mounted read-write")
    } else {
        item(
            "readonly",
            "File systems writable",
            Fail,
            format!("read-only after errors: {} (the storage is failing or was pulled out)", ro.join(", ")),
        )
    });
    let e = p["ext4_errors"].as_u64().unwrap_or(0);
    v.push(if e == 0 {
        item("fs_errors", "File system errors", Ok, "none recorded")
    } else {
        item("fs_errors", "File system errors", Warn, format!("{e} error(s) recorded by ext4: a check (fsck) at the next boot is advised"))
    });
    match p["oom_kills"].as_u64() {
        Some(0) => v.push(item("oom", "Out of memory", Ok, "no program was killed for memory since boot")),
        Some(n) => v.push(item("oom", "Out of memory", Warn, format!("{n} program(s) killed for lack of memory since boot"))),
        None => {}
    }
    v
}

pub fn to_json(items: &[Item]) -> Value {
    Value::Array(items.iter().map(|i| json!({ "id": i.id, "title": i.title, "status": i.status, "detail": i.detail })).collect())
}

/// Worst status of the last check (for the security checks and the dashboard).
pub fn last(app: &App) -> Option<Value> {
    app.db.setting("job.health.data").ok().flatten().and_then(|t| serde_json::from_str(&t).ok())
}

/// The hourly job: probe, evaluate, keep, and warn about what got worse.
pub async fn check(app: &Arc<App>) -> Result<String, String> {
    let r = app.netd.request(&crate::netctl::NetdRequest::HealthProbe).await.map_err(|e| e.to_string())?;
    if !r.ok {
        return Err(r.error.unwrap_or_else(|| "failed".into()));
    }
    let mut items = evaluate(&r.data);
    items.extend(crate::hwtrust::health_items());
    let before: std::collections::HashMap<String, String> = last(app)
        .and_then(|v| v["items"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|i| Some((i["id"].as_str()?.to_string(), i["status"].as_str()?.to_string())))
        .collect();
    let rank = |s: &str| match s {
        "fail" => 3,
        "warn" => 2,
        "unknown" => 1,
        _ => 0,
    };
    for i in &items {
        let now = serde_json::to_value(i.status).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
        let was = before.get(&i.id).map(String::as_str).unwrap_or("ok");
        if rank(&now) >= 2 && rank(&now) > rank(was) {
            warn!("health: {}: {}", i.title, i.detail);
        } else if rank(&now) < 2 && rank(was) >= 2 {
            info!("health: {} is fine again", i.title);
        }
    }
    let worst = items.iter().map(|i| i.status).max().unwrap_or(Status::Ok);
    let data = json!({ "checked": crate::db::unix_now(), "worst": worst, "items": to_json(&items), "raw": r.data });
    let _ = app.db.set_setting_quiet("job.health.data", &data.to_string());
    let bad = items.iter().filter(|i| i.status >= Status::Warn).count();
    Ok(if bad == 0 { format!("{} item(s) checked, all fine", items.len()) } else { format!("{bad} problem(s) of {} item(s)", items.len()) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn by<'a>(v: &'a [Item], id: &str) -> &'a Item {
        v.iter().find(|i| i.id == id).unwrap_or_else(|| panic!("no {id}"))
    }

    #[test]
    fn a_dying_sd_card_and_a_worn_ssd_are_flagged() {
        let p = json!({
            "disks": [
                { "name": "mmcblk0", "kind": "SD card", "io_errors": 4 },
                { "name": "sda", "kind": "SSD", "io_errors": 0, "smart": { "available": true, "passed": true, "wear_used": 91 } },
                { "name": "sdb", "kind": "USB drive", "io_errors": 0, "smart": { "available": false } },
                { "name": "mmcblk1", "kind": "eMMC", "io_errors": 0, "wear_used": 20, "eol": "normal" }
            ],
            "readonly_mounts": ["/"], "ext4_errors": 0, "oom_kills": 1
        });
        let v = evaluate(&p);
        assert_eq!(by(&v, "disk:mmcblk0").status, Status::Warn);
        assert_eq!(by(&v, "disk:sda").status, Status::Fail);
        assert_eq!(by(&v, "disk:sdb").status, Status::Ok, "a USB bridge hiding SMART is not a problem");
        assert_eq!(by(&v, "disk:mmcblk1").status, Status::Ok);
        assert_eq!(by(&v, "readonly").status, Status::Fail);
        assert_eq!(by(&v, "oom").status, Status::Warn);
    }

    #[test]
    fn smart_failure_and_failing_counters() {
        let p = json!({ "disks": [{ "name": "sda", "kind": "hard disk", "io_errors": 0, "smart": { "passed": false, "pending": 8 } }], "readonly_mounts": [] });
        let i = &evaluate(&p)[0];
        assert_eq!(i.status, Status::Fail);
        assert!(i.detail.contains("failing") && i.detail.contains("8 sectors waiting"), "{}", i.detail);
        let p = json!({ "disks": [{ "name": "sda", "kind": "SSD", "io_errors": 0, "smart": null }], "readonly_mounts": [] });
        assert_eq!(evaluate(&p)[0].status, Status::Unknown, "no smartmontools");
    }
}
