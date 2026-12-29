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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    Unknown,
    Warn,
    Fail,
}

#[derive(serde::Deserialize)]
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
    let log: Vec<String> = p["fs_log"]
        .as_array()
        .map(|a| a.iter().map(|x| format!("{} {}", x["count"].as_u64().unwrap_or(0), x["fs"].as_str().unwrap_or("?"))).collect())
        .unwrap_or_default();
    v.push(if e == 0 && !log.is_empty() {
        item(
            "fs_errors",
            "File system errors",
            Warn,
            format!(
                "{} error message(s) in the kernel log since the start: check the file system (fsck), and make a backup to another drive",
                log.join(", ")
            ),
        )
    } else if e == 0 {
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

/// The database saves and the certificate on the disk: what the check of the hour found.
fn saved_items(saves: anyhow::Result<Vec<String>>, cert: anyhow::Result<()>) -> Vec<Item> {
    use Status::*;
    let (title, cert_title) = ("Saved database", "Certificate file");
    vec![
        match saves {
            Result::Ok(v) if v.is_empty() => item("saves", title, Ok, "both saves match their checksums"),
            Result::Ok(v) => item("saves", title, Ok, format!("{} did not match the checksum. Written again, and good now", v.join(", "))),
            Err(e) => item("saves", title, Fail, format!("{e:#}. Make a backup to another drive now")),
        },
        match cert {
            Result::Ok(()) => item("certificate", cert_title, Ok, "the certificate and its key are good"),
            Err(e) => item(
                "certificate",
                cert_title,
                Fail,
                format!("damaged ({e:#}). The next start uses another certificate, and the apps ask to accept it"),
            ),
        },
    ]
}

pub fn to_json(items: &[Item]) -> Value {
    Value::Array(items.iter().map(|i| json!({ "id": i.id, "title": i.title, "status": i.status, "detail": i.detail })).collect())
}

/// Worst status of the last check (for the security checks and the dashboard).
pub fn last(app: &App) -> Option<Value> {
    app.db.setting("job.health.data").ok().flatten().and_then(|t| serde_json::from_str(&t).ok())
}

const DISK_READ: &str = "disk_read";

fn disk_read_item(r: &Value) -> Item {
    let gb = |k: &str| r[k].as_u64().unwrap_or(0) as f64 / 1e9;
    let (disk, bad) = (r["disk"].as_str().unwrap_or("?"), r["bad"].as_array().map_or(0, Vec::len));
    let read = format!("{:.1} of {:.1} GB of {disk} read", gb("good"), gb("size"));
    if bad > 0 {
        let text =
            format!("{read}. {bad} place(s) cannot be read: the storage is failing. Make a backup to another drive now, and replace it");
        return item(DISK_READ, "Read test of the system disk", Status::Fail, text);
    }
    let more = if r["next"].as_u64().unwrap_or(0) > 0 { ". The next test reads the rest" } else { "" };
    item(DISK_READ, "Read test of the system disk", Status::Ok, format!("{read} without an error{more}"))
}

/// The job of the month (D223): read the disk with the system on it, and put the result
/// beside the other checks.
pub async fn read_disk(app: &Arc<App>) -> Result<String, String> {
    // Where the next test goes on, and the bad places of the parts before.
    const DATA: &str = "job.disk_read.data";
    let before: Value = app.db.setting(DATA).ok().flatten().and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
    let from = before["next"].as_u64().unwrap_or(0);
    let mut r = app.netd.request(&crate::netctl::NetdRequest::DiskReadTest { from }).await.map_err(|e| e.to_string())?;
    if !r.ok {
        return Err(r.error.unwrap_or_else(|| "failed".into()));
    }
    // A place counts until a later test reads it: a good part says nothing about another one.
    let next = r.data["next"].as_u64().unwrap_or(0);
    let places = |v: &Value| v["bad"].as_array().map(|a| a.iter().filter_map(Value::as_u64).collect::<Vec<_>>()).unwrap_or_default();
    let mut bad = places(&before);
    bad.retain(|p| *p < from || (next > 0 && *p >= next));
    bad.extend(places(&r.data));
    r.data["bad"] = json!(bad);
    let _ = app.db.set_setting_quiet(DATA, &json!({ "next": next, "bad": bad }).to_string());
    let i = disk_read_item(&r.data);
    let text = i.detail.clone();
    if i.status == Status::Fail {
        warn!("health: {}: {}", i.title, i.detail);
    }
    let mut v = last(app).unwrap_or_else(|| json!({ "checked": crate::db::unix_now(), "items": [], "raw": {} }));
    let mut items: Vec<Item> = serde_json::from_value(v["items"].take()).unwrap_or_default();
    items.retain(|x| x.id != DISK_READ);
    items.push(i);
    v["worst"] = json!(items.iter().map(|i| i.status).max());
    v["items"] = to_json(&items);
    let _ = app.db.set_setting_quiet("job.health.data", &v.to_string());
    Ok(text)
}

/// The hourly job: probe, evaluate, keep, and warn about what got worse.
pub async fn check(app: &Arc<App>) -> Result<String, String> {
    // First, because it needs no helper.
    let a = app.clone();
    let saved = tokio::task::spawn_blocking(move || saved_items(a.db.check_saved(), crate::tls::check_files(&a.cfg.server.data_dir)))
        .await
        .map_err(|e| e.to_string())?;
    let r = app.netd.request(&crate::netctl::NetdRequest::HealthProbe).await.map_err(|e| e.to_string())?;
    if !r.ok {
        return Err(r.error.unwrap_or_else(|| "failed".into()));
    }
    let mut items = evaluate(&r.data);
    items.extend(saved);
    // The result of the last read test stays until the next one.
    let kept = last(app).and_then(|v| v["items"].as_array()?.iter().find(|i| i["id"] == DISK_READ).cloned());
    items.extend(kept.and_then(|i| serde_json::from_value(i).ok()));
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
    fn saved_files_that_changed_are_a_problem_only_until_they_are_good_again() {
        let good = saved_items(Ok(vec![]), Ok(()));
        assert!(good.iter().all(|i| i.status == Status::Ok));
        let v = saved_items(Ok(vec!["tapkvm.db".into()]), Err(anyhow::anyhow!("private key: none")));
        assert_eq!(by(&v, "saves").status, Status::Ok, "written again");
        assert!(by(&v, "saves").detail.contains("tapkvm.db"));
        assert_eq!(by(&v, "certificate").status, Status::Fail);
        assert_eq!(by(&saved_items(Err(anyhow::anyhow!("no space")), Ok(())), "saves").status, Status::Fail);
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
