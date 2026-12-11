//! Disk and system health, root side (DECISIONS.md D103).
//!
//! What a cheap single-board computer can actually tell us, per medium:
//!
//! * **SD cards** report no wear at all. What we can see is the kernel's
//!   I/O errors for the card and a root filesystem the kernel remounted
//!   read-only after errors: the usual way an SD card dies.
//! * **eMMC** reports its own wear in sysfs (`device/life_time`, two
//!   estimates in 10 % steps, and `device/pre_eol_info`, normal / 80 % / 90 %
//!   of spare blocks used). No extra tool needed.
//! * **SSD, HDD, NVMe** (USB or SATA or PCIe) report SMART through
//!   `smartctl` (smartmontools, which the installer adds): overall verdict,
//!   temperature, power-on hours, NVMe "percentage used", and the ATA
//!   counters that predict failure (reallocated, pending, uncorrectable).
//!   Many USB bridges hide SMART; that is reported as "not available", not
//!   as a problem.
//!
//! Plus, for the whole system: ext4 error counts, read-only mounts, OOM kills
//! since boot. Everything is best effort: a part that can't be read is
//! `null`, never an error for the whole probe. Parsers are pure functions over
//! the text they read, tested with fixtures.

use serde_json::{Value, json};
use std::path::Path;

fn read(p: impl AsRef<Path>) -> String {
    std::fs::read_to_string(p).unwrap_or_default().trim().to_string()
}

/// Whole disks worth reporting: not loop, RAM, zram or device-mapper devices,
/// and not partitions.
pub fn real_disk(name: &str) -> bool {
    !["loop", "ram", "zram", "dm-", "sr", "fd", "mtdblock", "nbd"].iter().any(|p| name.starts_with(p))
        && !name.contains("boot")
        && !name.contains("rpmb")
}

/// What kind of medium a block device is.
pub fn kind(name: &str, mmc_type: &str, rotational: bool, transport_usb: bool) -> &'static str {
    if name.starts_with("mmcblk") {
        return if mmc_type == "MMC" { "eMMC" } else { "SD card" };
    }
    if name.starts_with("nvme") {
        return "NVMe SSD";
    }
    match (rotational, transport_usb) {
        (true, true) => "USB hard disk",
        (true, false) => "hard disk",
        (false, true) => "USB drive",
        (false, false) => "SSD",
    }
}

/// eMMC `life_time` ("0x01 0x02") → worst estimate as a percentage range
/// start: 0x01 = 0–10 % used … 0x0A = 90–100 %, 0x0B = beyond its rated life.
pub fn emmc_life_used(life_time: &str) -> Option<u8> {
    life_time
        .split_whitespace()
        .filter_map(|v| u8::from_str_radix(v.trim_start_matches("0x"), 16).ok())
        .filter(|v| (1..=11).contains(v))
        .max()
        .map(|v| (v - 1) * 10)
}

/// eMMC `pre_eol_info`: 1 normal, 2 warning (80 % of spare blocks used), 3 urgent (90 %).
pub fn emmc_eol(pre_eol: &str) -> Option<&'static str> {
    match u8::from_str_radix(pre_eol.trim().trim_start_matches("0x"), 16).ok()? {
        1 => Some("normal"),
        2 => Some("warning"),
        3 => Some("urgent"),
        _ => None,
    }
}

/// The useful part of `smartctl --json -H -A -i` output.
pub fn parse_smart(v: &Value) -> Value {
    let attr = |id: u64| {
        v["ata_smart_attributes"]["table"]
            .as_array()
            .and_then(|t| t.iter().find(|a| a["id"].as_u64() == Some(id)))
            .and_then(|a| a["raw"]["value"].as_u64())
    };
    // SSD life left as reported by the ATA attributes some vendors use.
    let life_left = [231u64, 233, 177, 202].iter().find_map(|id| {
        v["ata_smart_attributes"]["table"].as_array()?.iter().find(|a| a["id"].as_u64() == Some(*id)).and_then(|a| a["value"].as_u64())
    });
    let nvme = &v["nvme_smart_health_information_log"];
    let used = nvme["percentage_used"].as_u64().or_else(|| life_left.map(|l| 100u64.saturating_sub(l)));
    json!({
        "available": v["smart_status"]["passed"].is_boolean(),
        "passed": v["smart_status"]["passed"].as_bool(),
        "model": v["model_name"].as_str(),
        "temperature": v["temperature"]["current"].as_u64(),
        "power_on_hours": v["power_on_time"]["hours"].as_u64(),
        "wear_used": used,
        "reallocated": attr(5),
        "pending": attr(197),
        "uncorrectable": attr(198),
        "media_errors": nvme["media_errors"].as_u64(),
    })
}

/// Kernel I/O errors per disk from kernel log lines ("I/O error, dev sda,",
/// "mmc0: …error", "Buffer I/O error on dev mmcblk0p2").
pub fn io_errors(log: &str, disk: &str) -> usize {
    log.lines()
        .filter(|l| {
            let l = l.to_ascii_lowercase();
            (l.contains("i/o error")
                && (l.contains(&format!("dev {disk}")) || l.contains(&format!("dev {disk}p")) || l.contains(&format!("{disk},"))))
                || (disk.starts_with("mmcblk") && l.contains("mmc") && (l.contains("timeout") || l.contains("crc error")))
        })
        .count()
}

/// Mount points mounted read-only that should be writable (from /proc/mounts).
pub fn readonly_mounts(mounts: &str) -> Vec<String> {
    mounts
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let (dev, mp, fs, opts) = (*f.first()?, *f.get(1)?, *f.get(2)?, *f.get(3)?);
            let real = dev.starts_with("/dev/")
                && !dev.starts_with("/dev/loop")
                && matches!(fs, "ext4" | "ext3" | "f2fs" | "btrfs" | "xfs" | "vfat");
            (real && opts.split(',').next() == Some("ro") && !mp.starts_with("/media/")).then(|| mp.to_string())
        })
        .collect()
}

/// `oom_kill` from /proc/vmstat.
pub fn oom_kills(vmstat: &str) -> Option<u64> {
    vmstat.lines().find_map(|l| l.strip_prefix("oom_kill ").and_then(|v| v.trim().parse().ok()))
}

async fn smart(dev: &str) -> Option<Value> {
    // smartctl's exit status is a bit mask (warnings set bits): read the JSON regardless.
    let out = tokio::process::Command::new("smartctl").args(["--json=c", "-H", "-A", "-i", &format!("/dev/{dev}")]).output();
    let out = tokio::time::timeout(std::time::Duration::from_secs(20), out).await.ok()?.ok()?;
    let v: Value = serde_json::from_slice(&out.stdout).ok()?;
    Some(parse_smart(&v))
}

async fn kernel_log() -> String {
    for (p, a) in [("journalctl", &["-k", "-b", "--no-pager", "-o", "cat", "-q"][..]), ("dmesg", &[][..])] {
        let run = tokio::time::timeout(std::time::Duration::from_secs(15), tokio::process::Command::new(p).args(a).output()).await;
        if let Ok(Ok(o)) = run
            && o.status.success()
        {
            return String::from_utf8_lossy(&o.stdout).into_owned();
        }
    }
    String::new()
}

/// Everything at once, for the server's health job and page.
pub async fn probe() -> Value {
    let have_smartctl = crate::netd_admin::run("smartctl", &["--version"], 5).await.is_ok();
    let klog = kernel_log().await;
    let mut disks = vec![];
    let mut names: Vec<String> = std::fs::read_dir("/sys/block")
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| real_disk(n)).collect())
        .unwrap_or_default();
    names.sort();
    for n in names {
        let b = Path::new("/sys/block").join(&n);
        let sectors: u64 = read(b.join("size")).parse().unwrap_or(0);
        if sectors == 0 {
            continue; // empty card reader slot
        }
        let mmc_type = read(b.join("device/type"));
        let rotational = read(b.join("queue/rotational")) == "1";
        let usb = std::fs::canonicalize(&b).map(|p| p.to_string_lossy().contains("/usb")).unwrap_or(false);
        let k = kind(&n, &mmc_type, rotational, usb);
        let model = [read(b.join("device/model")), read(b.join("device/name"))].into_iter().find(|s| !s.is_empty());
        let mut d = json!({
            "name": n, "kind": k, "model": model, "size_gb": (sectors as f64 * 512.0 / 1e9 * 10.0).round() / 10.0,
            "removable": read(b.join("removable")) == "1",
            "io_errors": io_errors(&klog, &n),
        });
        if k == "eMMC" {
            d["wear_used"] = json!(emmc_life_used(&read(b.join("device/life_time"))));
            d["eol"] = json!(emmc_eol(&read(b.join("device/pre_eol_info"))));
        } else if k != "SD card" {
            d["smart"] = if have_smartctl { smart(&n).await.unwrap_or(json!({ "available": false })) } else { Value::Null };
        }
        disks.push(d);
    }
    let ext4_errors: u64 = std::fs::read_dir("/sys/fs/ext4")
        .map(|d| d.flatten().map(|e| read(e.path().join("errors_count")).parse::<u64>().unwrap_or(0)).sum())
        .unwrap_or(0);
    json!({
        "disks": disks,
        "smartctl": have_smartctl,
        "readonly_mounts": readonly_mounts(&read("/proc/mounts")),
        "ext4_errors": ext4_errors,
        "oom_kills": oom_kills(&read("/proc/vmstat")),
        "uptime_s": read("/proc/uptime").split_whitespace().next().and_then(|s| s.parse::<f64>().ok()).map(|s| s as u64),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disks_partitions_and_virtual_devices_are_told_apart() {
        for n in ["mmcblk0", "sda", "nvme0n1"] {
            assert!(real_disk(n), "{n}");
        }
        for n in ["loop3", "ram0", "zram0", "dm-1", "mmcblk0boot0", "mmcblk0rpmb"] {
            assert!(!real_disk(n), "{n}");
        }
        assert_eq!(kind("mmcblk0", "SD", false, false), "SD card");
        assert_eq!(kind("mmcblk1", "MMC", false, false), "eMMC");
        assert_eq!(kind("sda", "", false, true), "USB drive");
        assert_eq!(kind("sdb", "", true, false), "hard disk");
    }

    #[test]
    fn emmc_wear_is_the_worse_of_the_two_estimates() {
        assert_eq!(emmc_life_used("0x01 0x01"), Some(0));
        assert_eq!(emmc_life_used("0x02 0x09"), Some(80));
        assert_eq!(emmc_life_used("0x0b 0x01"), Some(100), "beyond rated life");
        assert_eq!(emmc_life_used("0x00 0x00"), None, "not reported");
        assert_eq!(emmc_eol("0x03"), Some("urgent"));
        assert_eq!(emmc_eol(""), None);
    }

    #[test]
    fn smart_json_gives_verdict_wear_and_failure_counters() {
        let ata = json!({
            "model_name": "Some SSD", "smart_status": { "passed": true }, "temperature": { "current": 41 },
            "power_on_time": { "hours": 1200 },
            "ata_smart_attributes": { "table": [
                { "id": 5, "value": 100, "raw": { "value": 3 } },
                { "id": 231, "value": 88, "raw": { "value": 88 } },
                { "id": 197, "value": 100, "raw": { "value": 0 } }
            ] }
        });
        let s = parse_smart(&ata);
        assert_eq!((s["passed"].clone(), s["wear_used"].clone(), s["reallocated"].clone()), (json!(true), json!(12), json!(3)));
        let nvme = parse_smart(
            &json!({ "smart_status": { "passed": false }, "nvme_smart_health_information_log": { "percentage_used": 7, "media_errors": 2 } }),
        );
        assert_eq!((nvme["passed"].clone(), nvme["wear_used"].clone(), nvme["media_errors"].clone()), (json!(false), json!(7), json!(2)));
        assert_eq!(parse_smart(&json!({}))["available"], false, "USB bridge hiding SMART");
    }

    #[test]
    fn kernel_log_errors_mounts_and_oom_are_read() {
        let log = "blk_update_request: I/O error, dev mmcblk0, sector 123\nBuffer I/O error on dev mmcblk0p2, logical block 9\nmmc0: Timeout waiting for hardware interrupt.\nI/O error, dev sda, sector 1\nunrelated\n";
        assert_eq!(io_errors(log, "mmcblk0"), 3);
        assert_eq!(io_errors(log, "sda"), 1);
        assert_eq!(io_errors(log, "sdb"), 0);
        let mounts = "/dev/mmcblk0p2 / ext4 ro,relatime 0 0\n/dev/mmcblk0p1 /boot/firmware vfat rw 0 0\n/dev/sda1 /media/usb ext4 ro 0 0\nproc /proc proc rw 0 0\n";
        assert_eq!(readonly_mounts(mounts), vec!["/".to_string()], "a read-only USB stick under /media is the owner's choice");
        assert_eq!(oom_kills("pgfault 9\noom_kill 2\n"), Some(2));
    }
}
