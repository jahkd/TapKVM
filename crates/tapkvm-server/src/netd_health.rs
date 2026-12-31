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
//! Plus, for the whole system: ext4 error counts, errors of each file system in the kernel log, read-only mounts, OOM kills
//! since boot. Everything is best effort: a part that can't be read is
//! `null`, never an error for the whole probe. Parsers are pure functions over
//! the text they read, tested with fixtures.

use crate::netd_tools::host;
use serde_json::{Value, json};
use std::path::Path;
use std::time::Duration;

fn read(p: impl AsRef<Path>) -> String {
    std::fs::read_to_string(p).unwrap_or_default().trim().to_string()
}

// Which block devices are disks, and of what kind: shared with the hardware
// inventory (hwinfo.rs), which is also built where the root helper is not.
pub use crate::hwinfo::{kind, real_disk};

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

/// Mount points of file systems that turned read-only, from `/proc/self/mountinfo`. After an
/// error, the file system itself is read-only. A read-only mount of a writable file system, or
/// one that `/etc/fstab` asks for, is the owner's choice.
pub fn readonly_mounts(mountinfo: &str, fstab: &str) -> Vec<String> {
    let wanted = |mp: &str| {
        fstab.lines().map(|l| l.split_whitespace().collect::<Vec<_>>()).any(|f| {
            f.first().is_some_and(|d| !d.starts_with('#'))
                && f.get(1) == Some(&mp)
                && f.get(3).is_some_and(|o| o.split(',').any(|o| o == "ro"))
        })
    };
    mountinfo
        .lines()
        .filter_map(|l| {
            let (mount, system) = l.split_once(" - ")?;
            let mp = mount.split_whitespace().nth(4)?;
            let f: Vec<&str> = system.split_whitespace().collect();
            let (fs, dev, opts) = (*f.first()?, *f.get(1)?, *f.get(2)?);
            let real = dev.starts_with("/dev/")
                && !dev.starts_with("/dev/loop")
                && matches!(fs, "ext4" | "ext3" | "f2fs" | "btrfs" | "xfs" | "vfat");
            let read_only = opts.split(',').any(|o| matches!(o, "ro" | "emergency_ro"));
            (real && read_only && !mp.starts_with("/media/") && !wanted(mp)).then(|| mp.to_string())
        })
        .collect()
}

/// `oom_kill` from /proc/vmstat.
pub fn oom_kills(vmstat: &str) -> Option<u64> {
    vmstat.lines().find_map(|l| l.strip_prefix("oom_kill ").and_then(|v| v.trim().parse().ok()))
}

async fn smart(dev: &str) -> Option<Value> {
    // smartctl's exit status is a bit mask (warnings set bits): read the JSON regardless.
    let out = host::output("smartctl", &["--json=c", "-H", "-A", "-i", &format!("/dev/{dev}")], Some(20)).await?;
    let v: Value = serde_json::from_str(&out.stdout).ok()?;
    Some(parse_smart(&v))
}

async fn kernel_log() -> String {
    for (p, a) in [("journalctl", &["-k", "-b", "--no-pager", "-o", "cat", "-q"][..]), ("dmesg", &[][..])] {
        if let Some(o) = host::output(p, a, Some(15)).await
            && o.ok
        {
            return o.stdout;
        }
    }
    String::new()
}

/// Everything at once, for the server's health job and page.
pub async fn probe() -> Value {
    let have_smartctl = host::run("smartctl", &["--version"], 5).await.is_ok();
    let klog = kernel_log().await;
    let mut disks = vec![];
    let sys_block = host::path("/sys/block");
    let mut names: Vec<String> = std::fs::read_dir(&sys_block)
        .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| real_disk(n)).collect())
        .unwrap_or_default();
    names.sort();
    for n in names {
        let b = sys_block.join(&n);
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
    let ext4_errors: u64 = std::fs::read_dir(host::path("/sys/fs/ext4"))
        .map(|d| d.flatten().map(|e| read(e.path().join("errors_count")).parse::<u64>().unwrap_or(0)).sum())
        .unwrap_or(0);
    json!({
        "disks": disks,
        "smartctl": have_smartctl,
        "readonly_mounts": readonly_mounts(&read(host::path("/proc/self/mountinfo")), &read(host::path("/etc/fstab"))),
        "ext4_errors": ext4_errors,
        "fs_log": fs_log_errors(&klog).into_iter().map(|(fs, n)| json!({ "fs": fs, "count": n })).collect::<Vec<_>>(),
        "oom_kills": oom_kills(&read(host::path("/proc/vmstat"))),
        "uptime_s": read(host::path("/proc/uptime")).split_whitespace().next().and_then(|s| s.parse::<f64>().ok()).map(|s| s as u64),
    })
}

/// File systems that reported an error since the start, by kind, with the number of messages.
/// The words are those of the kernel, so this works on each distribution and processor.
/// ext4 also counts in sysfs, and keeps that number over a restart.
pub fn fs_log_errors(log: &str) -> Vec<(&'static str, usize)> {
    const KINDS: &[(&str, &str, &[&str])] = &[
        ("ext4", "ext4-fs", &["ext4-fs error", "mounting fs with errors"]),
        ("btrfs", "btrfs", &["btrfs error", "btrfs critical", "csum failed"]),
        ("xfs", "xfs (", &["corruption", "metadata i/o error", "shutting down filesystem"]),
        ("f2fs", "f2fs-fs", &["inconsistent", "corrupted", "f2fs-fs error"]),
        ("fat", "fat-fs", &["error,"]),
    ];
    let lines: Vec<String> = log.lines().map(str::to_ascii_lowercase).collect();
    let count = |start: &str, words: &[&str]| lines.iter().filter(|l| l.contains(start) && words.iter().any(|w| l.contains(w))).count();
    KINDS.iter().map(|(kind, start, words)| (*kind, count(start, words))).filter(|(_, n)| *n > 0).collect()
}

/// The disk or partition with the system on it, from `/proc/self/mountinfo`. `None`: there is
/// no such device (a container, ZFS).
pub fn system_disk(mountinfo: &str) -> Option<String> {
    let line = mountinfo.lines().rfind(|l| l.split(' ').nth(4) == Some("/"))?;
    let source = line.split_once(" - ")?.1.split(' ').nth(1)?;
    match source {
        // The name of a kernel that mounted it without an initramfs. No such file exists.
        "/dev/root" => Some(format!("/dev/block/{}", line.split(' ').nth(2)?)),
        s => s.starts_with("/dev/").then(|| s.to_string()),
    }
}

/// What a read test found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ReadTest {
    pub size: u64,
    /// Read without an error in this run.
    pub good: u64,
    /// Places of [`CHUNK`] bytes that gave an error.
    pub bad: Vec<u64>,
    /// Where the next run goes on. 0: this one reached the end.
    pub next: u64,
}

const CHUNK: usize = 4 << 20;
/// Then the test ends: the disk is bad, or gone.
const MAX_BAD: usize = 20;

/// Read `f` from `from` to the end, or until `limit` is over. `after` gets the end of each
/// place that was read (to pause, and to empty the memory of Linux).
pub fn read_test(
    f: &mut (impl std::io::Read + std::io::Seek),
    from: u64,
    limit: Duration,
    after: &dyn Fn(u64),
) -> std::io::Result<ReadTest> {
    use std::io::SeekFrom;
    let started = std::time::Instant::now();
    let size = f.seek(SeekFrom::End(0))?;
    let mut t = ReadTest { size, ..Default::default() };
    let mut at = if from < size { from } else { 0 };
    let mut buf = vec![0u8; CHUNK];
    while at < size {
        let n = (size - at).min(CHUNK as u64);
        f.seek(SeekFrom::Start(at))?;
        match f.read_exact(&mut buf[..n as usize]) {
            Ok(()) => t.good += n,
            Err(_) => t.bad.push(at),
        }
        at += n;
        after(at);
        if at < size && (started.elapsed() >= limit || t.bad.len() >= MAX_BAD) {
            t.next = at;
            break;
        }
    }
    Ok(t)
}

/// Read the disk with the system on it, to find places that cannot be read before the system
/// needs them (D223). It only reads. It has the lowest priority and pauses as long as it reads,
/// so that the video and the sound are not disturbed.
pub async fn disk_read_test(from: u64) -> anyhow::Result<Value> {
    let mountinfo = read(host::path("/proc/self/mountinfo"));
    let disk = system_disk(&mountinfo).ok_or_else(|| anyhow::anyhow!("this system is not on a disk that can be tested"))?;
    let mut f = std::fs::File::open(host::path(&disk)).map_err(|e| anyhow::anyhow!("{disk}: {e}"))?;
    let (tx, rx) = tokio::sync::oneshot::channel();
    // A thread of its own, because the low priority stays with the thread.
    std::thread::Builder::new().name("disk-read".into()).spawn(move || {
        #[cfg(target_os = "linux")]
        // SAFETY: plain numbers. Class 3 (idle) for this thread. A refusal changes nothing.
        unsafe {
            libc::syscall(libc::SYS_ioprio_set, 1, 0, 3 << 13);
        }
        #[cfg(target_os = "linux")]
        let fd = std::os::fd::AsRawFd::as_raw_fd(&f);
        let last = std::cell::Cell::new(std::time::Instant::now());
        let after = |_at: u64| {
            // SAFETY: `f` is open while the test runs. The call only drops clean pages.
            #[cfg(target_os = "linux")]
            unsafe {
                libc::posix_fadvise(fd, 0, 0, libc::POSIX_FADV_DONTNEED);
            }
            std::thread::sleep(last.get().elapsed().min(Duration::from_secs(5)));
            last.set(std::time::Instant::now());
        };
        let _ = tx.send(read_test(&mut f, from, Duration::from_secs(crate::netctl::DISK_READ_SECS), &after));
    })?;
    let t = rx.await??;
    Ok(json!({ "disk": disk, "size": t.size, "good": t.good, "bad": t.bad, "next": t.next }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A disk of `size` bytes with places that cannot be read.
    struct Disk {
        size: u64,
        at: u64,
        bad: Vec<u64>,
    }
    impl std::io::Seek for Disk {
        fn seek(&mut self, to: std::io::SeekFrom) -> std::io::Result<u64> {
            self.at = match to {
                std::io::SeekFrom::Start(n) => n,
                std::io::SeekFrom::End(n) => self.size.checked_add_signed(n).unwrap(),
                std::io::SeekFrom::Current(n) => self.at.checked_add_signed(n).unwrap(),
            };
            Ok(self.at)
        }
    }
    impl std::io::Read for Disk {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            let n = (b.len() as u64).min(self.size - self.at).min(1 << 20);
            if self.bad.iter().any(|p| (self.at..self.at + n).contains(p)) {
                return Err(std::io::Error::from_raw_os_error(5));
            }
            self.at += n;
            Ok(n as usize)
        }
    }

    #[test]
    fn the_read_test_finds_each_bad_place_and_goes_on_behind_it() {
        let c = CHUNK as u64;
        let long = Duration::from_secs(60);
        let mut d = Disk { size: 5 * c + 77, at: 0, bad: vec![] };
        assert_eq!(read_test(&mut d, 0, long, &|_| ()).unwrap(), ReadTest { size: 5 * c + 77, good: 5 * c + 77, bad: vec![], next: 0 });
        let mut d = Disk { size: 5 * c + 77, at: 0, bad: vec![c + 5, 5 * c + 1] };
        assert_eq!(read_test(&mut d, 0, long, &|_| ()).unwrap(), ReadTest { size: 5 * c + 77, good: 4 * c, bad: vec![c, 5 * c], next: 0 });
        // No time left: the next run goes on there, and a disk that became smaller starts again.
        let mut d = Disk { size: 5 * c, at: 0, bad: vec![] };
        let r = read_test(&mut d, 0, Duration::ZERO, &|_| ()).unwrap();
        assert_eq!((r.good, r.next), (c, c), "at least one place in each run");
        let r = read_test(&mut d, 4 * c, long, &|_| ()).unwrap();
        assert_eq!((r.good, r.next), (c, 0));
        assert_eq!(read_test(&mut d, 99 * c, long, &|_| ()).unwrap().good, 5 * c);
        // A disk that is gone gives an error everywhere: the test ends soon.
        let mut d = Disk { size: 900 * c, at: 0, bad: (0..900).map(|i| i * c).collect() };
        let r = read_test(&mut d, 0, long, &|_| ()).unwrap();
        assert_eq!((r.good, r.bad.len()), (0, MAX_BAD));
    }

    #[test]
    fn errors_of_each_file_system_are_counted() {
        let log = "EXT4-fs error (device mmcblk0p2): ext4_lookup:1855: inode #1: comm x: deleted inode referenced\n\
            EXT4-fs (mmcblk0p2): warning: mounting fs with errors, running e2fsck is recommended\n\
            BTRFS error (device sda2): bdev /dev/sda2 errs: wr 0, rd 0, flush 0, corrupt 3, gen 0\n\
            BTRFS warning (device sda2): csum failed root 5 ino 257 off 0\n\
            XFS (sda3): Metadata corruption detected at xfs_agf_read_verify\n\
            F2FS-fs (mmcblk0p3): inconsistent node block\n\
            FAT-fs (mmcblk0p1): error, fat_get_cluster: invalid cluster chain\n";
        assert_eq!(fs_log_errors(log), [("ext4", 2), ("btrfs", 2), ("xfs", 1), ("f2fs", 1), ("fat", 1)]);
        let quiet = "EXT4-fs (mmcblk0p2): mounted filesystem with ordered data mode. Quota mode: none.\n\
            EXT4-fs (mmcblk0p2): re-mounted. Opts: errors=remount-ro\n\
            FAT-fs (mmcblk0p1): Volume was not properly unmounted. Some data may be corrupt. Please run fsck.\n\
            BTRFS info (device sda2): using crc32c checksum algorithm\nXFS (sda3): Ending clean mount\n";
        assert_eq!(fs_log_errors(quiet), [], "a normal start");
    }

    #[test]
    fn the_system_disk_is_found_on_each_kind_of_system() {
        let mi = |src: &str, id: &str, fs: &str| {
            format!(
                "21 26 0:19 / /sys rw - sysfs sysfs rw\n26 1 {id} / / rw,noatime shared:1 - {fs} {src} rw\n30 26 8:1 / /boot rw - vfat /dev/sda1 rw\n"
            )
        };
        assert_eq!(system_disk(&mi("/dev/mmcblk0p2", "179:2", "ext4")).as_deref(), Some("/dev/mmcblk0p2"));
        assert_eq!(system_disk(&mi("/dev/mapper/vg-root", "253:0", "xfs")).as_deref(), Some("/dev/mapper/vg-root"));
        assert_eq!(system_disk(&mi("/dev/nvme0n1p3", "0:31", "btrfs")).as_deref(), Some("/dev/nvme0n1p3"));
        assert_eq!(system_disk(&mi("/dev/root", "179:2", "ext4")).as_deref(), Some("/dev/block/179:2"), "a kernel that mounted it itself");
        assert_eq!(system_disk(&mi("overlay", "0:50", "overlay")), None, "a container");
        assert_eq!(system_disk(&mi("rpool/ROOT/debian", "0:25", "zfs")), None);
    }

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
        let mounts = "26 1 179:2 / / ro,relatime shared:1 - ext4 /dev/mmcblk0p2 ro\n\
            27 26 179:1 / /boot/firmware rw - vfat /dev/mmcblk0p1 rw,errors=remount-ro\n\
            28 26 8:1 / /media/usb ro - ext4 /dev/sda1 ro\n\
            29 26 0:5 / /proc rw - proc proc rw\n";
        assert_eq!(readonly_mounts(mounts, ""), vec!["/".to_string()], "a read-only USB stick under /media is the owner's choice");
        // Only this mount is read-only, the file system is not: somebody wanted it, as Docker for `:ro`.
        assert!(readonly_mounts("30 26 8:1 /conf /etc/tapkvm ro,relatime - ext4 /dev/sda1 rw\n", "").is_empty());
        // Newer kernels keep "rw" after an error and add this option.
        assert_eq!(readonly_mounts("26 1 179:2 / / rw,relatime - ext4 /dev/mmcblk0p2 rw,emergency_ro\n", ""), ["/"]);
        // /etc/fstab asks for it.
        let boot = "27 26 179:1 / /boot ro - ext4 /dev/mmcblk0p1 ro\n";
        assert!(readonly_mounts(boot, "# the card\nUUID=1 /boot ext4 defaults,ro 0 2\n").is_empty());
        assert_eq!(readonly_mounts(boot, "UUID=1 /boot ext4 defaults,errors=remount-ro 0 2\n"), ["/boot"]);
        assert_eq!(oom_kills("pgfault 9\noom_kill 2\n"), Some(2));
    }
}
