//! Settings recommended for the hardware (D93).
//!
//! TapKVM runs on a 512 MB Pi Zero with an SD card and on PCs with an SSD and
//! gigabytes of memory. What should live in RAM and how often to write
//! differs:
//! - **Little memory** (under 1 GB): nothing that can live on disk is kept in
//!   RAM. The system log goes to disk, kept small; the installer makes `/tmp`
//!   a small RAM disk and leaves `/var/tmp` on disk.
//! - **SD card, eMMC or an unknown disk** (flash that wears out): TapKVM's
//!   database is saved every 10 minutes. With enough memory the system log
//!   stays in RAM. The same rule ([`Disk::wears`]) makes recordings there an
//!   accepted risk (`recording::wear_risk`).
//! - **SSD, hard disk:** wear isn't the concern. Everything goes to disk and
//!   the database is saved every 5 minutes, so less is lost at a power cut.
//!
//! In **automatic** mode (`storage.auto`, the default) the storage settings
//! are these recommendations, re-checked at every start. A new board or more
//! memory takes effect at the next boot and is noted in the audit trail.
//! Turning automatic off keeps whatever the owner sets in the admin page.
//! `tapkvm-server hardware` shows what was detected and recommended.

use crate::storage::StorageSettings;
use serde::Serialize;
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Disk {
    SdCard,
    Emmc,
    Ssd,
    Rotating,
    Unknown,
}

impl Disk {
    pub fn label(self) -> &'static str {
        match self {
            Disk::SdCard => "SD card",
            Disk::Emmc => "eMMC",
            Disk::Ssd => "SSD",
            Disk::Rotating => "hard disk",
            Disk::Unknown => "unknown disk",
        }
    }
    /// Does writing often wear it out? SD cards and eMMC are flash without the
    /// spare area and wear levelling of an SSD; an unknown disk: be careful.
    /// The one rule for the save interval and for recordings.
    pub fn wears(self) -> bool {
        matches!(self, Disk::SdCard | Disk::Emmc | Disk::Unknown)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Hardware {
    pub ram_mb: u64,
    pub cpus: usize,
    pub disk: Disk,
    /// The block device `/` is on (`mmcblk0`, `nvme0n1`, `sda`).
    pub disk_device: String,
}

/// Memory below this counts as little (MB).
pub const SMALL_RAM_MB: u64 = 1024;

impl Hardware {
    pub fn small_ram(&self) -> bool {
        self.ram_mb < SMALL_RAM_MB
    }
    /// One line for the audit trail and the admin page.
    pub fn summary(&self) -> String {
        format!("{} MB memory, {} CPU cores, system on {} ({})", self.ram_mb, self.cpus, self.disk.label(), self.disk_device)
    }
}

/// `/proc/meminfo` MemTotal in MB.
pub fn ram_mb(meminfo: &str) -> u64 {
    meminfo
        .lines()
        .find_map(|l| l.strip_prefix("MemTotal:"))
        .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
        .map(|kb| kb / 1024)
        .unwrap_or(0)
}

/// The block device holding `/`, from `/proc/self/mountinfo` (field 10 is the
/// source, e.g. `/dev/mmcblk0p2`), reduced to the whole disk (`mmcblk0`).
pub fn root_device(mountinfo: &str) -> Option<String> {
    let src = mountinfo.lines().find_map(|l| {
        let (left, right) = l.split_once(" - ")?;
        (left.split_whitespace().nth(4)? == "/").then(|| right.split_whitespace().nth(1).map(str::to_string))?
    })?;
    let dev = src.strip_prefix("/dev/")?;
    Some(whole_disk(dev))
}

/// `mmcblk0p2` -> `mmcblk0`, `nvme0n1p3` -> `nvme0n1`, `sda1` -> `sda`.
pub fn whole_disk(part: &str) -> String {
    if (part.starts_with("mmcblk") || part.starts_with("nvme"))
        && let Some(i) = part.rfind('p')
    {
        let (base, num) = part.split_at(i);
        if num.len() > 1 && num[1..].chars().all(|c| c.is_ascii_digit()) && base.chars().last().is_some_and(|c| c.is_ascii_digit()) {
            return base.to_string();
        }
        return part.to_string();
    }
    // mmcblk1 / nvme0n1 without a partition: already the whole disk.
    if part.starts_with("mmcblk") || part.starts_with("nvme") {
        return part.to_string();
    }
    part.trim_end_matches(|c: char| c.is_ascii_digit()).to_string()
}

/// What kind of disk `dev` is, from sysfs under `sys` (`/sys` on a device).
pub fn disk_kind(sys: &Path, dev: &str) -> Disk {
    let block = sys.join("block").join(dev);
    if dev.starts_with("mmcblk") {
        return match std::fs::read_to_string(block.join("device/type")).map(|t| t.trim().to_string()).as_deref() {
            Ok("SD") => Disk::SdCard,
            Ok("MMC") => Disk::Emmc,
            _ => Disk::Unknown,
        };
    }
    match std::fs::read_to_string(block.join("queue/rotational")).map(|t| t.trim().to_string()).as_deref() {
        Ok("0") => Disk::Ssd,
        Ok("1") => Disk::Rotating,
        _ => Disk::Unknown,
    }
}

/// This machine.
pub fn detect() -> Hardware {
    let ram = ram_mb(&std::fs::read_to_string("/proc/meminfo").unwrap_or_default());
    let dev = root_device(&std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default()).unwrap_or_default();
    // Overlay roots, containers: no block device to judge by.
    let disk = if dev.is_empty() { Disk::Unknown } else { disk_kind(Path::new("/sys"), &dev) };
    Hardware { ram_mb: ram, cpus: std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1), disk, disk_device: dev }
}

/// The storage settings recommended for `hw`.
pub fn recommend(hw: &Hardware) -> StorageSettings {
    let d = StorageSettings::default();
    let wears = hw.disk.wears();
    StorageSettings {
        // An SD card is spared; elsewhere less is lost at a power cut.
        flush_minutes: if wears { 10 } else { 5 },
        security_flush_seconds: d.security_flush_seconds,
        // Little memory: the log goes to disk. Plenty and an SD card: RAM.
        journal_on_sd: hw.small_ram() || !wears,
        journal_sync_minutes: if wears { 15 } else { 5 },
        journal_max_mb: if hw.small_ram() {
            32
        } else if wears {
            64
        } else {
            128
        },
    }
}

/// Why, in words, for the admin page and `tapkvm-server hardware`.
pub fn reasons(hw: &Hardware) -> Vec<String> {
    let mut r = vec![];
    if hw.small_ram() {
        r.push(format!("less than {SMALL_RAM_MB} MB of memory: the system log is kept on disk (small), not in RAM"));
    }
    if hw.disk.wears() {
        r.push(format!("system on {}: the database is saved every 10 minutes to spare it", hw.disk.label()));
        if !hw.small_ram() {
            r.push("enough memory: the system log stays in RAM (lost at reboot, but TapKVM's own logs are saved either way)".into());
        }
    } else {
        r.push(format!("system on {}: saved every 5 minutes, system log on disk", hw.disk.label()));
    }
    r
}

static DETECTED: std::sync::OnceLock<Hardware> = std::sync::OnceLock::new();

/// Detected once per start (memory and disks don't change while running).
pub fn current() -> &'static Hardware {
    DETECTED.get_or_init(detect)
}

/// Automatic mode on? (default yes)
pub fn auto(app: &crate::app::App) -> bool {
    app.setting_bool("storage.auto", true)
}

/// At start: note a hardware change in the audit trail (the recommended
/// values then apply by themselves in automatic mode).
pub fn check_at_start(db: &crate::db::Db) {
    let hw = current();
    let now = hw.summary();
    let before = db.setting("hw.last").ok().flatten();
    if before.as_deref() != Some(now.as_str()) {
        let what = match &before {
            Some(b) => format!("was: {b}, now: {now}"),
            None => format!("first seen: {now}"),
        };
        let _ = db.audit("system", "", "hardware.detected", &what, "ok");
        let _ = db.set_setting_quiet("hw.last", &now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hw(ram: u64, disk: Disk) -> Hardware {
        Hardware { ram_mb: ram, cpus: 1, disk, disk_device: "x".into() }
    }

    #[test]
    fn recommendations_follow_memory_and_disk() {
        // Pi Zero W: 512 MB, SD card.
        let z = recommend(&hw(427, Disk::SdCard));
        assert_eq!((z.journal_on_sd, z.journal_max_mb, z.flush_minutes), (true, 32, 10));
        // Pi 4 with 4 GB on an SD card: log in RAM, card spared.
        let p = recommend(&hw(3800, Disk::SdCard));
        assert_eq!((p.journal_on_sd, p.flush_minutes), (false, 10));
        // PC with an SSD: everything on disk, saved more often.
        let pc = recommend(&hw(16000, Disk::Ssd));
        assert_eq!((pc.journal_on_sd, pc.flush_minutes, pc.journal_max_mb), (true, 5, 128));
        // Unknown disk and eMMC: treated like an SD card.
        assert_eq!(recommend(&hw(2000, Disk::Unknown)).flush_minutes, 10);
        assert_eq!(recommend(&hw(2000, Disk::Emmc)).flush_minutes, 10);
        // Every recommendation is inside the limits the page enforces.
        for r in [z, p, pc] {
            r.validate().unwrap();
        }
    }

    #[test]
    fn one_wear_rule_for_saving_and_recording() {
        for (d, wears) in [(Disk::SdCard, true), (Disk::Emmc, true), (Disk::Unknown, true), (Disk::Ssd, false), (Disk::Rotating, false)] {
            assert_eq!(d.wears(), wears, "{d:?}");
            assert_eq!(recommend(&hw(2000, d)).flush_minutes, if wears { 10 } else { 5 }, "{d:?}");
        }
        // Recording asks through the same rule (recording.rs uses Disk::wears).
        assert!(include_str!("recording.rs").contains("disk.wears()"));
    }

    #[test]
    fn reads_memory_and_the_root_disk() {
        assert_eq!(ram_mb("MemTotal:         437448 kB\nMemFree: 1 kB\n"), 427);
        let mi = "22 1 179:2 / / rw,noatime shared:1 - ext4 /dev/mmcblk0p2 rw\n25 22 0:5 / /dev rw - devtmpfs udev rw\n";
        assert_eq!(root_device(mi).as_deref(), Some("mmcblk0"));
        assert_eq!(whole_disk("nvme0n1p3"), "nvme0n1");
        assert_eq!(whole_disk("sda1"), "sda");
        assert_eq!(whole_disk("mmcblk1"), "mmcblk1");
        let root = crate::testtmp::dir("hw");
        let put = |rel: &str, t: &str| {
            let p = root.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        };
        put("block/mmcblk0/device/type", "SD\n");
        put("block/mmcblk1/device/type", "MMC\n");
        put("block/nvme0n1/queue/rotational", "0\n");
        put("block/sda/queue/rotational", "1\n");
        assert_eq!(disk_kind(&root, "mmcblk0"), Disk::SdCard);
        assert_eq!(disk_kind(&root, "mmcblk1"), Disk::Emmc);
        assert_eq!(disk_kind(&root, "nvme0n1"), Disk::Ssd);
        assert_eq!(disk_kind(&root, "sda"), Disk::Rotating);
        assert_eq!(disk_kind(&root, "vda"), Disk::Unknown);
        let _ = std::fs::remove_dir_all(&root);
    }
}
