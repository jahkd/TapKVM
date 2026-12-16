//! Hardware inventory (DECISIONS.md D122): what this device is made of.
//!
//! * **Network interfaces**: Ethernet, Wi-Fi, USB network adapters, bridges
//!   and virtual ones, with state, speed, addresses, driver and bus.
//! * **Bluetooth** adapters.
//! * **Storage devices**: SD cards, eMMC, NVMe (M.2/PCIe), SATA and USB
//!   disks, with model, size and where they are mounted.
//! * **PCI/PCIe** devices, named from the system's `pci.ids` when it has one.
//! * **Sensors**: temperatures, fans and voltages the kernel reports.
//! * **Video devices** (capture boards, HDMI bridge chips, encoders), **sound
//!   cards** and **power supplies** (batteries, mains).
//! * **Memory modules**, from the SMBIOS table only root can read (the root
//!   helper answers that part).
//! * **CPU clock** and **firmware** details.
//!
//! The job *Watch for hardware changes* compares the parts with the last run
//! and audits what appeared or went (`parts`, `changes`, `watch`).
//!
//! Everything is read from the kernel's own tables (`/sys`, `/proc`): no root,
//! no extra packages, the same on every board, CPU type and distribution; a
//! table a system doesn't have is simply an empty list. Hardware addresses
//! and serial numbers identify the device, so they are returned only to
//! people who manage the network or the system (as for the neighbours, D54).
//!
//! All parsing is pure (paths and texts are parameters) so it is tested
//! without hardware.

use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;

/// A file's text, trimmed; `None` when missing, unreadable or empty.
fn rd(p: &Path) -> Option<String> {
    let s = std::fs::read_to_string(p).ok()?;
    let s = s.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    (!s.is_empty()).then(|| s.to_string())
}

/// The last part of what a symlink points to (`driver` → `brcmfmac`).
fn link_name(p: &Path) -> Option<String> {
    std::fs::read_link(p).ok()?.file_name()?.to_str().map(str::to_string)
}

/// Directory entries by name, sorted (sysfs order is not stable).
fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> =
        std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
    v.sort();
    v
}

fn hex(s: &str) -> Option<u32> {
    u32::from_str_radix(s.trim().trim_start_matches("0x"), 16).ok()
}

// ------------------------------------------------------------ interfaces

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Iface {
    pub name: String,
    /// Ethernet, Wi-Fi, USB network adapter, bridge, virtual, other.
    pub kind: &'static str,
    /// The kernel's word: up, down, dormant, unknown…
    pub state: String,
    pub mac: Option<String>,
    pub speed_mbps: Option<u32>,
    pub mtu: Option<u32>,
    pub driver: Option<String>,
    /// What it is attached to: usb, sdio, pci, platform…
    pub bus: Option<String>,
    /// Addresses with prefix length, e.g. `192.168.1.20/24`.
    pub addresses: Vec<String>,
}

/// What kind of network interface this is. `arp_type`: `/sys/class/net/*/type`
/// (1 = Ethernet-like, 772 = loopback).
pub fn iface_kind(arp_type: u32, wireless: bool, bridge: bool, has_device: bool, bus: Option<&str>) -> &'static str {
    match (arp_type, wireless, bridge, has_device, bus) {
        (772, ..) => "loopback",
        (_, true, ..) => "Wi-Fi",
        (_, _, true, ..) => "bridge",
        (_, _, _, false, _) => "virtual",
        (1, _, _, _, Some("usb")) => "USB network adapter",
        (1, ..) => "Ethernet",
        _ => "other",
    }
}

/// Interfaces under `net` (`/sys/class/net`), without the loopback.
/// `addrs`: (interface, address/prefix) pairs from the system.
pub fn interfaces(net: &Path, addrs: &[(String, String)], show_ids: bool) -> Vec<Iface> {
    let mut out = vec![];
    for name in names(net) {
        let d = net.join(&name);
        let arp_type = rd(&d.join("type")).and_then(|t| t.parse().ok()).unwrap_or(0);
        let has_device = d.join("device").exists();
        let bus = link_name(&d.join("device/subsystem"));
        let kind = iface_kind(
            arp_type,
            d.join("wireless").exists() || d.join("phy80211").exists(),
            d.join("bridge").exists(),
            has_device,
            bus.as_deref(),
        );
        if kind == "loopback" {
            continue;
        }
        out.push(Iface {
            kind,
            state: rd(&d.join("operstate")).unwrap_or_else(|| "unknown".into()),
            mac: rd(&d.join("address")).filter(|m| show_ids && m != "00:00:00:00:00:00"),
            // A link that is down reports -1 (or an error).
            speed_mbps: rd(&d.join("speed")).and_then(|s| s.parse::<i64>().ok()).filter(|s| *s > 0).map(|s| s as u32),
            mtu: rd(&d.join("mtu")).and_then(|s| s.parse().ok()),
            driver: link_name(&d.join("device/driver")),
            bus,
            addresses: addrs.iter().filter(|(i, _)| *i == name).map(|(_, a)| a.clone()).collect(),
            name,
        });
    }
    out
}

#[cfg(unix)]
/// Number of leading one bits of a netmask given as bytes.
pub fn prefix_len(mask: &[u8]) -> u32 {
    mask.iter().map(|b| b.count_ones()).sum()
}

/// This system's interface addresses as (interface, address/prefix), without
/// link-local IPv6 (every interface has one; it says nothing).
#[cfg(unix)]
pub fn addresses() -> Vec<(String, String)> {
    let mut out = vec![];
    // SAFETY: getifaddrs fills a list this code only reads and then frees
    // with freeifaddrs; every pointer is checked before it is dereferenced.
    unsafe {
        // getifaddrs sets the head of the list when it succeeds (a null head is an empty list).
        let mut head = std::mem::MaybeUninit::<*mut libc::ifaddrs>::uninit();
        if libc::getifaddrs(head.as_mut_ptr()) != 0 {
            return out;
        }
        let head = head.assume_init();
        let mut p = head;
        while !p.is_null() {
            let a = &*p;
            p = a.ifa_next;
            if a.ifa_addr.is_null() || a.ifa_name.is_null() {
                continue;
            }
            let name = std::ffi::CStr::from_ptr(a.ifa_name).to_string_lossy().into_owned();
            match (*a.ifa_addr).sa_family as i32 {
                libc::AF_INET => {
                    let ip = std::net::Ipv4Addr::from((*(a.ifa_addr as *const libc::sockaddr_in)).sin_addr.s_addr.to_ne_bytes());
                    let bits = if a.ifa_netmask.is_null() {
                        32
                    } else {
                        prefix_len(&(*(a.ifa_netmask as *const libc::sockaddr_in)).sin_addr.s_addr.to_ne_bytes())
                    };
                    out.push((name, format!("{ip}/{bits}")));
                }
                libc::AF_INET6 => {
                    let ip = std::net::Ipv6Addr::from((*(a.ifa_addr as *const libc::sockaddr_in6)).sin6_addr.s6_addr);
                    if ip.segments()[0] & 0xffc0 == 0xfe80 {
                        continue;
                    }
                    let bits = if a.ifa_netmask.is_null() {
                        128
                    } else {
                        prefix_len(&(*(a.ifa_netmask as *const libc::sockaddr_in6)).sin6_addr.s6_addr)
                    };
                    out.push((name, format!("{ip}/{bits}")));
                }
                _ => {}
            }
        }
        libc::freeifaddrs(head);
    }
    out
}

#[cfg(not(unix))]
pub fn addresses() -> Vec<(String, String)> {
    vec![]
}

// -------------------------------------------------------------- bluetooth

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Bluetooth {
    pub name: String,
    pub address: Option<String>,
    pub bus: Option<String>,
}

/// Adapters under `bt` (`/sys/class/bluetooth`); connections (`hci0:64`) are skipped.
pub fn bluetooth(bt: &Path, show_ids: bool) -> Vec<Bluetooth> {
    names(bt)
        .into_iter()
        .filter(|n| n.starts_with("hci") && !n.contains(':'))
        .map(|name| {
            let d = bt.join(&name);
            Bluetooth { address: rd(&d.join("address")).filter(|_| show_ids), bus: link_name(&d.join("device/subsystem")), name }
        })
        .collect()
}

// ---------------------------------------------------------------- storage

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Disk {
    pub name: String,
    /// SD card, eMMC, NVMe SSD, SSD, hard disk, USB drive, USB hard disk.
    pub kind: &'static str,
    pub model: Option<String>,
    pub size_bytes: u64,
    pub removable: bool,
    /// mmc, nvme, usb, sata (through the SCSI layer), virtio…
    pub connection: Option<String>,
    pub serial: Option<String>,
    /// Where its file systems are mounted (`/`, `/boot/firmware`…).
    pub mounts: Vec<String>,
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

/// Mount points of the file systems on `disk` (`sda`, `mmcblk0`, `nvme0n1`),
/// from the text of `/proc/mounts`.
pub fn mounts_of(mounts: &str, disk: &str) -> Vec<String> {
    let mut v: Vec<String> = mounts
        .lines()
        .filter_map(|l| {
            let mut f = l.split_whitespace();
            let dev = f.next()?.strip_prefix("/dev/")?;
            let rest = dev.strip_prefix(disk)?;
            // The disk itself or one of its partitions (`sda1`, `mmcblk0p2`), not `sdab`.
            let part = rest.strip_prefix('p').unwrap_or(rest);
            (part.is_empty() || part.chars().all(|c| c.is_ascii_digit())).then(|| f.next().map(|m| m.replace("\\040", " ")))?
        })
        .collect();
    v.sort();
    v.dedup();
    v
}

/// How a disk is attached, from the sysfs path its `device` link resolves to.
pub fn connection(name: &str, device_path: &str) -> Option<&'static str> {
    if name.starts_with("mmcblk") {
        Some("mmc")
    } else if name.starts_with("nvme") {
        Some("nvme (PCIe)")
    } else if device_path.contains("/usb") {
        Some("usb")
    } else if name.starts_with("vd") || device_path.contains("virtio") {
        Some("virtio")
    } else if device_path.contains("/ata") {
        Some("sata")
    } else if name.starts_with("sd") {
        Some("scsi")
    } else {
        None
    }
}

/// Whole disks under `block` (`/sys/block`). `mounts`: the text of `/proc/mounts`.
pub fn disks(block: &Path, mounts: &str, show_ids: bool) -> Vec<Disk> {
    let mut out = vec![];
    for name in names(block).into_iter().filter(|n| real_disk(n)) {
        let d = block.join(&name);
        let size = rd(&d.join("size")).and_then(|s| s.parse::<u64>().ok()).unwrap_or(0) * 512;
        if size == 0 {
            continue; // an empty card reader slot
        }
        let path = std::fs::canonicalize(d.join("device")).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let conn = connection(&name, &path);
        let model = [rd(&d.join("device/vendor")), rd(&d.join("device/model")).or_else(|| rd(&d.join("device/name")))]
            .into_iter()
            .flatten()
            .filter(|s| s != "ATA")
            .collect::<Vec<_>>()
            .join(" ");
        out.push(Disk {
            kind: kind(
                &name,
                &rd(&d.join("device/type")).unwrap_or_default(),
                rd(&d.join("queue/rotational")).as_deref() == Some("1"),
                conn == Some("usb"),
            ),
            model: (!model.is_empty()).then_some(model),
            size_bytes: size,
            removable: rd(&d.join("removable")).as_deref() == Some("1"),
            connection: conn.map(str::to_string),
            serial: rd(&d.join("device/serial")).filter(|_| show_ids),
            mounts: mounts_of(mounts, &name),
            name,
        });
    }
    out
}

// -------------------------------------------------------------------- pci

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Pci {
    /// Position on the bus, e.g. `0000:01:00.0`.
    pub slot: String,
    pub class: &'static str,
    pub vendor_id: String,
    pub device_id: String,
    pub vendor: Option<String>,
    pub device: Option<String>,
    pub driver: Option<String>,
}

/// What a PCI device is, from its class code (`0x010802` → NVMe controller).
pub fn pci_class(code: u32) -> &'static str {
    match (code >> 16 & 0xff, code >> 8 & 0xff) {
        (0x01, 0x08) => "NVMe controller",
        (0x01, 0x06) => "SATA controller",
        (0x01, 0x04) => "RAID controller",
        (0x01, _) => "storage controller",
        (0x02, 0x80) => "network controller",
        (0x02, _) => "Ethernet controller",
        (0x03, _) => "display controller",
        (0x04, 0x01 | 0x03) => "audio device",
        (0x04, _) => "multimedia device",
        (0x05, _) => "memory controller",
        (0x06, 0x00) => "host bridge",
        (0x06, 0x04) => "PCI bridge",
        (0x06, _) => "bridge",
        (0x07, _) => "communication controller",
        (0x08, _) => "system peripheral",
        (0x0c, 0x03) => "USB controller",
        (0x0c, 0x05) => "SMBus",
        (0x0c, _) => "serial bus controller",
        (0x0d, 0x11) => "Bluetooth controller",
        (0x0d, 0x80) => "wireless controller",
        (0x0d, _) => "wireless controller",
        (0x10, _) => "encryption controller",
        (0x11, _) => "signal processing controller",
        (0x12, _) => "processing accelerator",
        _ => "device",
    }
}

/// Names for the wanted (vendor, device) pairs from the text of `pci.ids`:
/// `vvvv  Vendor` lines, each followed by `\tdddd  Device` lines.
pub fn pci_names(ids: &str, wanted: &[(u32, u32)]) -> HashMap<(u32, u32), (String, Option<String>)> {
    let mut out: HashMap<(u32, u32), (String, Option<String>)> = HashMap::new();
    let mut vendor: Option<(u32, &str)> = None;
    for l in ids.lines() {
        if l.starts_with('#') || l.trim().is_empty() || l.starts_with("\t\t") {
            continue;
        }
        if let Some(dev) = l.strip_prefix('\t') {
            let Some((v, vname)) = vendor else { continue };
            let Some((id, name)) = dev.split_once("  ") else { continue };
            if let Some(d) = hex(id).filter(|d| wanted.contains(&(v, *d))) {
                out.insert((v, d), (vname.to_string(), Some(name.trim().to_string())));
            }
        } else if l.starts_with('C') {
            break; // the device-class list follows the vendors
        } else if let Some((id, name)) = l.split_once("  ") {
            vendor = hex(id).map(|v| (v, name.trim()));
            // A vendor is known even when its device is not listed.
            if let Some((v, vname)) = vendor {
                for (_, d) in wanted.iter().filter(|(wv, _)| *wv == v) {
                    out.entry((v, *d)).or_insert_with(|| (vname.to_string(), None));
                }
            }
        }
    }
    out
}

/// Devices under `devs` (`/sys/bus/pci/devices`). `ids`: the text of the
/// system's `pci.ids`, or empty when it has none (then only numbers are shown).
pub fn pci(devs: &Path, ids: &str) -> Vec<Pci> {
    let raw: Vec<(String, u32, u32, u32, Option<String>)> = names(devs)
        .into_iter()
        .filter_map(|slot| {
            let d = devs.join(&slot);
            Some((
                slot,
                hex(&rd(&d.join("vendor"))?)?,
                hex(&rd(&d.join("device"))?)?,
                rd(&d.join("class")).and_then(|c| hex(&c)).unwrap_or(0),
                link_name(&d.join("driver")),
            ))
        })
        .collect();
    let wanted: Vec<(u32, u32)> = raw.iter().map(|r| (r.1, r.2)).collect();
    let known = if ids.is_empty() { HashMap::new() } else { pci_names(ids, &wanted) };
    raw.into_iter()
        .map(|(slot, v, d, class, driver)| {
            let n = known.get(&(v, d));
            Pci {
                slot,
                class: pci_class(class),
                vendor_id: format!("{v:04x}"),
                device_id: format!("{d:04x}"),
                vendor: n.map(|n| n.0.clone()),
                device: n.and_then(|n| n.1.clone()),
                driver,
            }
        })
        .collect()
}

/// Where distributions keep `pci.ids` (package `hwdata` or `pciutils`).
pub const PCI_IDS: &[&str] = &["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids", "/usr/share/pci.ids"];

// ---------------------------------------------------------------- sensors

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Sensor {
    /// The chip or zone, e.g. `cpu_thermal`, `nvme`, `k10temp`.
    pub chip: String,
    pub label: String,
    /// temperature (°C), fan (rpm) or voltage (V).
    pub kind: &'static str,
    pub value: f64,
    pub unit: &'static str,
}

/// Readings under `hwmon` (`/sys/class/hwmon`): `tempN_input` in thousandths
/// of a degree, `fanN_input` in rpm, `inN_input` in millivolts.
pub fn sensors(hwmon: &Path) -> Vec<Sensor> {
    let mut out = vec![];
    for h in names(hwmon) {
        let d = hwmon.join(&h);
        let chip = rd(&d.join("name")).unwrap_or(h);
        for f in names(&d) {
            let Some(stem) = f.strip_suffix("_input") else { continue };
            let (kind, unit, scale) = if stem.starts_with("temp") {
                ("temperature", "°C", 1000.0)
            } else if stem.starts_with("fan") {
                ("fan", "rpm", 1.0)
            } else if stem.starts_with("in") {
                ("voltage", "V", 1000.0)
            } else {
                continue;
            };
            let Some(raw) = rd(&d.join(&f)).and_then(|v| v.parse::<f64>().ok()) else { continue };
            out.push(Sensor {
                chip: chip.clone(),
                label: rd(&d.join(format!("{stem}_label"))).unwrap_or_else(|| stem.to_string()),
                kind,
                value: (raw / scale * 100.0).round() / 100.0,
                unit,
            });
        }
    }
    out
}

// ------------------------------------------- capture, sound, power (D122)

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Capture {
    /// `video0`, `v4l-subdev0`…
    pub name: String,
    /// What the driver calls it: `unicam-image`, `tc358743 10-000f`, `USB Video`.
    pub label: String,
    pub driver: Option<String>,
}

/// Video devices under `v4l` (`/sys/class/video4linux`): capture boards,
/// cameras, HDMI bridge chips and the hardware encoders.
pub fn capture(v4l: &Path) -> Vec<Capture> {
    names(v4l)
        .into_iter()
        .map(|name| {
            let d = v4l.join(&name);
            Capture { label: rd(&d.join("name")).unwrap_or_default(), driver: link_name(&d.join("device/driver")), name }
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Sound {
    pub index: u32,
    pub id: String,
    pub driver: String,
    pub name: String,
}

/// Sound cards from the text of `/proc/asound/cards`:
/// ` 0 [tc358743       ]: simple-card - tc358743` (the next line repeats the name).
pub fn sound_cards(text: &str) -> Vec<Sound> {
    text.lines()
        .filter_map(|l| {
            let (head, rest) = l.split_once("]:")?;
            let (idx, id) = head.split_once('[')?;
            let (driver, name) = rest.split_once(" - ").unwrap_or((rest, ""));
            Some(Sound { index: idx.trim().parse().ok()?, id: id.trim().into(), driver: driver.trim().into(), name: name.trim().into() })
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Power {
    pub name: String,
    /// Battery, Mains, USB, UPS…
    pub kind: String,
    /// Charging, Discharging, Full…
    pub status: Option<String>,
    pub percent: Option<u8>,
    pub online: Option<bool>,
}

/// Batteries and power inputs under `ps` (`/sys/class/power_supply`).
pub fn power(ps: &Path) -> Vec<Power> {
    names(ps)
        .into_iter()
        .map(|name| {
            let d = ps.join(&name);
            Power {
                kind: rd(&d.join("type")).unwrap_or_else(|| "unknown".into()),
                status: rd(&d.join("status")),
                percent: rd(&d.join("capacity")).and_then(|c| c.parse().ok()),
                online: rd(&d.join("online")).map(|o| o == "1"),
                name,
            }
        })
        .collect()
}

// ------------------------------------------- memory modules (root, SMBIOS)

#[cfg(unix)]
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct MemoryModule {
    pub slot: String,
    pub size_mb: u64,
    /// DDR4, DDR5, LPDDR4…
    pub kind: Option<&'static str>,
    pub speed_mhz: Option<u32>,
    pub maker: Option<String>,
    pub part: Option<String>,
    pub serial: Option<String>,
}

#[cfg(unix)]
fn smbios_memory_type(t: u8) -> Option<&'static str> {
    Some(match t {
        0x12 => "DDR",
        0x13 => "DDR2",
        0x18 => "DDR3",
        0x1a => "DDR4",
        0x1b => "LPDDR",
        0x1c => "LPDDR2",
        0x1d => "LPDDR3",
        0x1e => "LPDDR4",
        0x22 => "DDR5",
        0x23 => "LPDDR5",
        _ => return None,
    })
}

#[cfg(unix)]
/// Fitted memory modules from a raw SMBIOS table (`/sys/firmware/dmi/tables/DMI`,
/// readable by root only): the type 17 structures. Empty slots are skipped;
/// a damaged table gives what could be read, never a panic.
pub fn memory_modules(dmi: &[u8], show_ids: bool) -> Vec<MemoryModule> {
    let mut out = vec![];
    let mut p = 0usize;
    while p + 4 <= dmi.len() {
        let (ty, len) = (dmi[p], dmi[p + 1] as usize);
        if len < 4 || p + len > dmi.len() {
            break;
        }
        let body = &dmi[p..p + len];
        // The strings follow the structure, each ended by a zero, the set by two.
        let mut q = p + len;
        let mut strings: Vec<String> = vec![];
        loop {
            let Some(end) = dmi.get(q..).and_then(|r| r.iter().position(|b| *b == 0)) else {
                q = dmi.len();
                break;
            };
            if end == 0 {
                q += if strings.is_empty() { 2 } else { 1 };
                break;
            }
            strings.push(String::from_utf8_lossy(&dmi[q..q + end]).trim().to_string());
            q += end + 1;
        }
        if ty == 127 {
            break;
        }
        if ty == 17 && len >= 0x15 {
            let u16at = |o: usize| body.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
            let s = |o: usize| {
                body.get(o)
                    .and_then(|i| strings.get((*i as usize).checked_sub(1)?))
                    .filter(|v| !v.is_empty() && crate::stats::real_model(v) && !v.eq_ignore_ascii_case("unknown"))
                    .cloned()
            };
            let raw = u16at(0x0c).unwrap_or(0);
            let size_mb = match raw {
                0 | 0xffff => 0,
                0x7fff => body.get(0x1c..0x20).map_or(0, |b| u64::from(u32::from_le_bytes([b[0], b[1], b[2], b[3]]) & 0x7fff_ffff)),
                v if v & 0x8000 != 0 => u64::from(v & 0x7fff) / 1024,
                v => u64::from(v),
            };
            if size_mb > 0 {
                out.push(MemoryModule {
                    slot: s(0x10).unwrap_or_else(|| format!("slot {}", out.len() + 1)),
                    size_mb,
                    kind: body.get(0x12).and_then(|t| smbios_memory_type(*t)),
                    speed_mhz: u16at(0x15).filter(|v| *v != 0 && *v != 0xffff).map(u32::from),
                    maker: s(0x17),
                    part: s(0x1a),
                    serial: s(0x18).filter(|_| show_ids),
                });
            }
        }
        if q <= p {
            break;
        }
        p = q;
    }
    out
}

#[cfg(unix)]
/// What only root can read (the root helper answers this): memory modules
/// and a PC's serial number. Boards without SMBIOS give an empty answer.
pub fn root_facts(root: &Path) -> serde_json::Value {
    let dmi = std::fs::read(root.join("sys/firmware/dmi/tables/DMI")).unwrap_or_default();
    let real = |s: Option<String>| s.filter(|v| crate::stats::real_model(v));
    serde_json::json!({
        "memory_modules": memory_modules(&dmi, true),
        "serial": real(rd(&root.join("sys/class/dmi/id/product_serial"))).or_else(|| real(rd(&root.join("sys/class/dmi/id/board_serial")))),
    })
}

/// Put the root helper's answer into an inventory; serial numbers only when
/// the reader may see them.
pub fn merge_root(inv: &mut serde_json::Value, mut root: serde_json::Value, show_ids: bool) {
    if let Some(mods) = root["memory_modules"].as_array_mut() {
        if !show_ids {
            for m in mods.iter_mut() {
                m["serial"] = serde_json::Value::Null;
            }
        }
        inv["memory_modules"] = serde_json::Value::Array(std::mem::take(mods));
    }
    if show_ids && inv["firmware"]["serial"].is_null() && root["serial"].is_string() {
        inv["firmware"]["serial"] = root["serial"].take();
    }
}

// ------------------------------------------------------ change watch (D122)

/// The parts whose coming or going is worth a line in the audit trail, as
/// key → words. The key holds what identifies the part (address, serial
/// number) so a swapped disk of the same model is noticed; the words are
/// what is shown and never hold an identifier. Left out on purpose: virtual
/// interfaces and bridges (containers make and remove them all day), USB
/// devices other than disks and network adapters (keyboards come and go),
/// sensors and power supplies.
pub fn parts(inv: &serde_json::Value) -> std::collections::BTreeMap<String, String> {
    let mut m = std::collections::BTreeMap::new();
    let s = |v: &serde_json::Value| v.as_str().unwrap_or("").to_string();
    let each = |k: &str| inv[k].as_array().cloned().unwrap_or_default();
    for i in each("interfaces") {
        if matches!(i["kind"].as_str(), Some("virtual" | "bridge")) {
            continue;
        }
        m.insert(format!("net|{}|{}", s(&i["name"]), s(&i["mac"])), format!("network interface {} ({})", s(&i["name"]), s(&i["kind"])));
    }
    for b in each("bluetooth") {
        m.insert(format!("bt|{}|{}", s(&b["name"]), s(&b["address"])), format!("Bluetooth adapter {}", s(&b["name"])));
    }
    for d in each("disks") {
        let size = d["size_bytes"].as_u64().unwrap_or(0);
        let model = d["model"].as_str().map(|x| format!(", {x}")).unwrap_or_default();
        m.insert(
            format!("disk|{}|{}|{}|{size}", s(&d["name"]), s(&d["model"]), s(&d["serial"])),
            format!("disk {} ({}{model}, {:.1} GB)", s(&d["name"]), s(&d["kind"]), size as f64 / 1e9),
        );
    }
    for p in each("pci") {
        let what = [p["vendor"].as_str(), p["device"].as_str()].into_iter().flatten().collect::<Vec<_>>().join(" ");
        m.insert(
            format!("pci|{}|{}:{}", s(&p["slot"]), s(&p["vendor_id"]), s(&p["device_id"])),
            format!(
                "PCI {} at {} ({}:{}{}{what})",
                s(&p["class"]),
                s(&p["slot"]),
                s(&p["vendor_id"]),
                s(&p["device_id"]),
                if what.is_empty() { "" } else { ", " }
            ),
        );
    }
    for c in each("capture") {
        m.insert(format!("video|{}|{}", s(&c["name"]), s(&c["label"])), format!("video device {} ({})", s(&c["name"]), s(&c["label"])));
    }
    for c in each("sound") {
        m.insert(format!("sound|{}|{}", s(&c["id"]), s(&c["driver"])), format!("sound card {} ({})", s(&c["id"]), s(&c["driver"])));
    }
    m
}

/// (added, removed) words between two part lists.
pub fn changes(
    known: &std::collections::BTreeMap<String, String>,
    now: &std::collections::BTreeMap<String, String>,
) -> (Vec<String>, Vec<String>) {
    (
        now.iter().filter(|(k, _)| !known.contains_key(*k)).map(|(_, v)| v.clone()).collect(),
        known.iter().filter(|(k, _)| !now.contains_key(*k)).map(|(_, v)| v.clone()).collect(),
    )
}

/// The job "Watch for hardware changes": compare with what was there at the
/// last run; each part that appeared or went is audited and logged as a
/// warning (which reaches alerts). The first run only records what is there.
pub async fn watch(app: &crate::app::App) -> Result<String, String> {
    let inv = tokio::task::spawn_blocking(|| collect(true)).await.map_err(|e| e.to_string())?;
    let now = parts(&inv);
    let known: Option<std::collections::BTreeMap<String, String>> =
        app.db.setting("job.hardware.data").ok().flatten().and_then(|t| serde_json::from_str(&t).ok());
    let text = serde_json::to_string(&now).map_err(|e| e.to_string())?;
    let Some(known) = known else {
        let _ = app.db.set_setting_quiet("job.hardware.data", &text);
        return Ok(format!("recorded {} part(s) to compare with from now on", now.len()));
    };
    let (added, removed) = changes(&known, &now);
    for (list, action, word) in [(&added, "hardware.added", "appeared"), (&removed, "hardware.removed", "is gone")] {
        for p in list {
            crate::api::audit(app, "system", "-", action, p, "ok");
            tracing::warn!("hardware: {p} {word}");
        }
    }
    if added.is_empty() && removed.is_empty() {
        return Ok(format!("no change: {} part(s)", now.len()));
    }
    let _ = app.db.set_setting_quiet("job.hardware.data", &text);
    Ok(format!("{} appeared, {} gone", added.len(), removed.len()))
}

// -------------------------------------------------------- cpu and firmware

/// CPU clock of the first core, in MHz: (now, lowest, highest), and the governor.
pub fn cpu_clock(cpu0: &Path) -> serde_json::Value {
    let mhz = |f: &str| rd(&cpu0.join("cpufreq").join(f)).and_then(|v| v.parse::<u64>().ok()).map(|k| k / 1000);
    serde_json::json!({
        "now_mhz": mhz("scaling_cur_freq"),
        "min_mhz": mhz("cpuinfo_min_freq"),
        "max_mhz": mhz("cpuinfo_max_freq"),
        "governor": rd(&cpu0.join("cpufreq/scaling_governor")),
    })
}

/// Firmware and maker details: PCs report them through DMI, boards through
/// the device tree. `root`: the file system root (`/`).
pub fn firmware(root: &Path, show_ids: bool) -> serde_json::Value {
    let dmi = root.join("sys/class/dmi/id");
    let dt = root.join("proc/device-tree");
    let real = |s: Option<String>| s.filter(|v| crate::stats::real_model(v));
    let bios = [rd(&dmi.join("bios_vendor")), rd(&dmi.join("bios_version")), rd(&dmi.join("bios_date"))]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
    serde_json::json!({
        "vendor": real(rd(&dmi.join("sys_vendor"))).or_else(|| real(rd(&dmi.join("board_vendor")))),
        "board": real(rd(&dmi.join("board_name"))),
        "firmware": bios,
        "boot": if root.join("sys/firmware/efi").exists() { "UEFI" } else if dt.exists() { "device tree" } else { "BIOS" },
        // Root-only on PCs (then absent); boards publish theirs in the device tree.
        "serial": rd(&dt.join("serial-number")).or_else(|| real(rd(&dmi.join("product_serial")))).filter(|_| show_ids),
    })
}

/// The whole inventory of this system.
pub fn collect(show_ids: bool) -> serde_json::Value {
    let ids = PCI_IDS.iter().find_map(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    let mounts = std::fs::read_to_string("/proc/mounts").unwrap_or_default();
    let mem_mb = crate::stats::parse_meminfo(&std::fs::read_to_string("/proc/meminfo").unwrap_or_default()).map(|m| m.0 / 1024);
    let sys = Path::new("/sys");
    serde_json::json!({
        "system": crate::stats::info(),
        "memory_mb": mem_mb,
        "cpu_clock": cpu_clock(&sys.join("devices/system/cpu/cpu0")),
        "firmware": firmware(Path::new("/"), show_ids),
        "interfaces": interfaces(&sys.join("class/net"), &addresses(), show_ids),
        "bluetooth": bluetooth(&sys.join("class/bluetooth"), show_ids),
        "disks": disks(&sys.join("block"), &mounts, show_ids),
        "pci": pci(&sys.join("bus/pci/devices"), &ids),
        "pci_named": !ids.is_empty(),
        "usb": crate::devices::usb_devices(&sys.join("bus/usb/devices")),
        "sensors": sensors(&sys.join("class/hwmon")),
        "capture": capture(&sys.join("class/video4linux")),
        "sound": sound_cards(&std::fs::read_to_string("/proc/asound/cards").unwrap_or_default()),
        "power": power(&sys.join("class/power_supply")),
        // Filled in by the root helper where there is one (SMBIOS is root-only).
        "memory_modules": [],
        // Addresses and serial numbers are left out for people who may only look.
        "ids_shown": show_ids,
    })
}

#[cfg(test)]
mod tests {
    /// The interface list walks getifaddrs' linked list to its end; the loopback
    /// interface is on every Linux machine (and in every container).
    #[cfg(target_os = "linux")]
    #[test]
    fn addresses_include_the_loopback_interface() {
        let a = addresses();
        assert!(a.iter().any(|(n, ip)| n == "lo" && ip == "127.0.0.1/8"), "no lo 127.0.0.1/8 in {a:?}");
        assert!(!a.iter().any(|(_, ip)| ip.starts_with("fe80")), "link-local IPv6 is left out: {a:?}");
    }

    use super::*;
    use std::path::PathBuf;

    /// A scratch sysfs tree; removed when dropped.
    struct Tree(PathBuf);
    impl Tree {
        fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("tapkvm-hwinfo-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Tree(p)
        }
        fn file(&self, rel: &str, text: &str) -> &Self {
            let p = self.0.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
            self
        }
        fn dir(&self, rel: &str) -> &Self {
            std::fs::create_dir_all(self.0.join(rel)).unwrap();
            self
        }
        #[cfg(unix)]
        fn link(&self, rel: &str, to: &str) -> &Self {
            let p = self.0.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::os::unix::fs::symlink(to, p).unwrap();
            self
        }
    }
    impl Drop for Tree {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn interface_kinds() {
        assert_eq!(iface_kind(772, false, false, false, None), "loopback");
        assert_eq!(iface_kind(1, true, false, true, Some("sdio")), "Wi-Fi");
        assert_eq!(iface_kind(1, false, false, true, Some("platform")), "Ethernet");
        assert_eq!(iface_kind(1, false, false, true, Some("pci")), "Ethernet");
        assert_eq!(iface_kind(1, false, false, true, Some("usb")), "USB network adapter");
        assert_eq!(iface_kind(1, false, true, false, None), "bridge");
        assert_eq!(iface_kind(1, false, false, false, None), "virtual", "veth, docker, tailscale");
        assert_eq!(iface_kind(65534, false, false, false, None), "virtual");
    }

    #[cfg(unix)]
    #[test]
    fn interfaces_from_sysfs_hide_addresses_from_viewers() {
        let t = Tree::new("net");
        t.file("lo/type", "772\n").file("lo/operstate", "unknown\n").file("lo/address", "00:00:00:00:00:00\n");
        t.file("wlan0/type", "1\n")
            .file("wlan0/operstate", "up\n")
            .file("wlan0/address", "b8:27:eb:00:11:22\n")
            .file("wlan0/mtu", "1500\n");
        t.dir("wlan0/wireless")
            .dir("wlan0/device")
            .link("wlan0/device/driver", "../../drivers/brcmfmac")
            .link("wlan0/device/subsystem", "../../bus/sdio");
        t.file("eth0/type", "1\n").file("eth0/operstate", "down\n").file("eth0/address", "dc:a6:32:00:00:01\n").file("eth0/speed", "-1\n");
        t.dir("eth0/device").link("eth0/device/subsystem", "../../bus/platform");
        t.file("eth1/type", "1\n")
            .file("eth1/operstate", "up\n")
            .file("eth1/speed", "1000\n")
            .dir("eth1/device")
            .link("eth1/device/subsystem", "../../bus/usb");
        let addrs = vec![("wlan0".to_string(), "192.168.1.20/24".to_string()), ("lo".to_string(), "127.0.0.1/8".to_string())];
        let v = interfaces(&t.0, &addrs, true);
        assert_eq!(v.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(), ["eth0", "eth1", "wlan0"], "sorted, no loopback");
        let w = v.iter().find(|i| i.name == "wlan0").unwrap();
        assert_eq!((w.kind, w.state.as_str(), w.driver.as_deref(), w.bus.as_deref()), ("Wi-Fi", "up", Some("brcmfmac"), Some("sdio")));
        assert_eq!(w.mac.as_deref(), Some("b8:27:eb:00:11:22"));
        assert_eq!(w.addresses, ["192.168.1.20/24"]);
        assert_eq!(v[0].speed_mbps, None, "a link that is down has no speed");
        assert_eq!((v[1].kind, v[1].speed_mbps), ("USB network adapter", Some(1000)));
        assert!(interfaces(&t.0, &addrs, false).iter().all(|i| i.mac.is_none()), "no hardware addresses for viewers");
        assert!(interfaces(Path::new("/nonexistent-tapkvm"), &[], true).is_empty(), "a system without the table");
    }

    #[test]
    fn netmask_prefix_lengths() {
        assert_eq!(prefix_len(&[255, 255, 255, 0]), 24);
        assert_eq!(prefix_len(&[255, 255, 252, 0]), 22);
        assert_eq!(prefix_len(&[0xff; 8]), 64);
    }

    #[test]
    fn mounts_belong_to_their_disk_only() {
        let m = "/dev/mmcblk0p2 / ext4 rw 0 0\n/dev/mmcblk0p1 /boot/firmware vfat rw 0 0\n/dev/sda1 /mnt/My\\040Disk ext4 rw 0 0\n/dev/sdab1 /mnt/other ext4 rw 0 0\ntmpfs /run tmpfs rw 0 0\n/dev/nvme0n1p3 /home ext4 rw 0 0\n";
        assert_eq!(mounts_of(m, "mmcblk0"), ["/", "/boot/firmware"]);
        assert_eq!(mounts_of(m, "sda"), ["/mnt/My Disk"], "not sdab's");
        assert_eq!(mounts_of(m, "nvme0n1"), ["/home"]);
        assert!(mounts_of(m, "sdb").is_empty());
    }

    #[test]
    fn disk_connections() {
        assert_eq!(connection("mmcblk0", ""), Some("mmc"));
        assert_eq!(connection("nvme0n1", "/sys/devices/pci0000:00/0000:00:01.1/0000:01:00.0/nvme/nvme0"), Some("nvme (PCIe)"));
        assert_eq!(
            connection("sda", "/sys/devices/platform/soc/3f980000.usb/usb1/1-1/1-1.2/1-1.2:1.0/host0/target0:0:0/0:0:0:0"),
            Some("usb")
        );
        assert_eq!(connection("sda", "/sys/devices/pci0000:00/0000:00:17.0/ata1/host0/target0:0:0/0:0:0:0"), Some("sata"));
        assert_eq!(connection("vda", "/sys/devices/pci0000:00/0000:00:04.0/virtio1"), Some("virtio"));
    }

    #[test]
    fn disks_from_sysfs() {
        let t = Tree::new("block");
        t.file("mmcblk0/size", "31116288\n").file("mmcblk0/queue/rotational", "0\n").file("mmcblk0/removable", "0\n");
        t.file("mmcblk0/device/type", "SD\n").file("mmcblk0/device/name", "SC16G\n").file("mmcblk0/device/serial", "0x12345678\n");
        t.file("mmcblk0boot0/size", "8192\n");
        t.file("loop0/size", "100\n").file("zram0/size", "100\n");
        t.file("sdb/size", "0\n"); // empty card reader
        t.file("nvme0n1/size", "1000215216\n")
            .file("nvme0n1/queue/rotational", "0\n")
            .file("nvme0n1/device/model", "Samsung SSD 980 500GB\n");
        let v = disks(&t.0, "/dev/mmcblk0p2 / ext4 rw 0 0\n", true);
        assert_eq!(v.iter().map(|d| d.name.as_str()).collect::<Vec<_>>(), ["mmcblk0", "nvme0n1"]);
        assert_eq!((v[0].kind, v[0].model.as_deref(), v[0].size_bytes), ("SD card", Some("SC16G"), 31116288 * 512));
        assert_eq!((v[0].connection.as_deref(), v[0].serial.as_deref()), (Some("mmc"), Some("0x12345678")));
        assert_eq!(v[0].mounts, ["/"]);
        assert_eq!((v[1].kind, v[1].model.as_deref()), ("NVMe SSD", Some("Samsung SSD 980 500GB")));
        assert!(disks(&t.0, "", false).iter().all(|d| d.serial.is_none()), "no serial numbers for viewers");
    }

    #[test]
    fn pci_classes_and_names() {
        assert_eq!(pci_class(0x010802), "NVMe controller");
        assert_eq!(pci_class(0x020000), "Ethernet controller");
        assert_eq!(pci_class(0x028000), "network controller");
        assert_eq!(pci_class(0x030000), "display controller");
        assert_eq!(pci_class(0x0c0330), "USB controller");
        assert_eq!(pci_class(0x060400), "PCI bridge");
        assert_eq!(pci_class(0xff0000), "device");
        let ids = "# comment\n1022  Advanced Micro Devices, Inc. [AMD]\n\t14d8  Ryzen 7000 Root Complex\n\t\t1022 14d8  Subsystem\n144d  Samsung Electronics Co Ltd\n\ta809  NVMe SSD Controller 980\nC 00  Unclassified device\n\t00  Non-VGA\n";
        let n = pci_names(ids, &[(0x1022, 0x14d8), (0x144d, 0xa809), (0x144d, 0xffff), (0x9999, 0x0001)]);
        assert_eq!(n[&(0x1022, 0x14d8)], ("Advanced Micro Devices, Inc. [AMD]".to_string(), Some("Ryzen 7000 Root Complex".to_string())));
        assert_eq!(n[&(0x144d, 0xa809)].1.as_deref(), Some("NVMe SSD Controller 980"));
        assert_eq!(n[&(0x144d, 0xffff)], ("Samsung Electronics Co Ltd".to_string(), None), "the maker is known even if the device is not");
        assert!(!n.contains_key(&(0x9999, 0x0001)));
    }

    #[test]
    fn pci_devices_from_sysfs_with_and_without_the_name_list() {
        let t = Tree::new("pci");
        t.file("0000:01:00.0/vendor", "0x144d\n").file("0000:01:00.0/device", "0xa809\n").file("0000:01:00.0/class", "0x010802\n");
        t.file("0000:00:00.0/vendor", "0x1022\n").file("0000:00:00.0/device", "0x14d8\n").file("0000:00:00.0/class", "0x060000\n");
        t.file("broken/vendor", "zz\n");
        let v = pci(&t.0, "144d  Samsung Electronics Co Ltd\n\ta809  NVMe SSD Controller 980\n");
        assert_eq!(v.len(), 2, "an entry that can't be read is skipped");
        assert_eq!((v[0].slot.as_str(), v[0].class, v[0].vendor.as_deref()), ("0000:00:00.0", "host bridge", None));
        assert_eq!(
            (v[1].class, v[1].vendor_id.as_str(), v[1].device.as_deref()),
            ("NVMe controller", "144d", Some("NVMe SSD Controller 980"))
        );
        assert!(pci(&t.0, "").iter().all(|p| p.vendor.is_none() && p.device_id.len() == 4), "numbers only without pci.ids");
        assert!(pci(Path::new("/nonexistent-tapkvm"), "").is_empty(), "a board without PCI");
    }

    #[test]
    fn sensors_are_scaled_and_labelled() {
        let t = Tree::new("hwmon");
        t.file("hwmon0/name", "cpu_thermal\n").file("hwmon0/temp1_input", "47774\n");
        t.file("hwmon1/name", "nct6775\n").file("hwmon1/fan1_input", "1250\n").file("hwmon1/fan1_label", "CPU fan\n");
        t.file("hwmon1/in0_input", "1016\n").file("hwmon1/temp2_input", "not a number\n").file("hwmon1/temp1_max", "90000\n");
        let v = sensors(&t.0);
        assert_eq!(v.len(), 3, "{v:?}");
        assert_eq!(
            (v[0].chip.as_str(), v[0].label.as_str(), v[0].kind, v[0].value, v[0].unit),
            ("cpu_thermal", "temp1", "temperature", 47.77, "°C")
        );
        assert!(v.iter().any(|s| s.label == "CPU fan" && s.value == 1250.0 && s.unit == "rpm"));
        assert!(v.iter().any(|s| s.kind == "voltage" && s.value == 1.02));
    }

    #[test]
    fn cpu_clock_and_firmware() {
        let t = Tree::new("fw");
        t.file("cpu0/cpufreq/scaling_cur_freq", "700000\n")
            .file("cpu0/cpufreq/cpuinfo_max_freq", "1000000\n")
            .file("cpu0/cpufreq/scaling_governor", "ondemand\n");
        let c = cpu_clock(&t.0.join("cpu0"));
        assert_eq!((c["now_mhz"].as_u64(), c["max_mhz"].as_u64(), c["governor"].as_str()), (Some(700), Some(1000), Some("ondemand")));
        assert!(cpu_clock(Path::new("/nonexistent-tapkvm"))["now_mhz"].is_null(), "no frequency scaling: nothing, not an error");
        t.file("proc/device-tree/serial-number", "00000000abcdef12\0");
        let f = firmware(&t.0, true);
        assert_eq!((f["boot"].as_str(), f["serial"].as_str()), (Some("device tree"), Some("00000000abcdef12")));
        assert!(firmware(&t.0, false)["serial"].is_null(), "no serial number for viewers");
        let pc = Tree::new("fw-pc");
        pc.file("sys/class/dmi/id/sys_vendor", "LENOVO\n").file("sys/class/dmi/id/bios_version", "N3HET80W\n").dir("sys/firmware/efi");
        let f = firmware(&pc.0, true);
        assert_eq!((f["vendor"].as_str(), f["boot"].as_str(), f["firmware"].as_str()), (Some("LENOVO"), Some("UEFI"), Some("N3HET80W")));
    }

    #[test]
    fn capture_sound_and_power() {
        let t = Tree::new("v4l");
        t.file("video0/name", "unicam-image\n").file("v4l-subdev0/name", "tc358743 10-000f\n");
        let v = capture(&t.0);
        assert_eq!(
            v.iter().map(|c| (c.name.as_str(), c.label.as_str())).collect::<Vec<_>>(),
            [("v4l-subdev0", "tc358743 10-000f"), ("video0", "unicam-image")]
        );
        let cards = " 0 [tc358743       ]: simple-card - tc358743\n                      tc358743\n 1 [vc4hdmi        ]: vc4-hdmi - vc4-hdmi\n                      vc4-hdmi\n";
        let s = sound_cards(cards);
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].index, s[0].id.as_str(), s[0].driver.as_str(), s[0].name.as_str()), (0, "tc358743", "simple-card", "tc358743"));
        assert!(sound_cards("--- no soundcards ---\n").is_empty());
        let p = Tree::new("ps");
        p.file("BAT0/type", "Battery\n").file("BAT0/status", "Discharging\n").file("BAT0/capacity", "81\n");
        p.file("AC/type", "Mains\n").file("AC/online", "1\n");
        let v = power(&p.0);
        assert_eq!((v[0].name.as_str(), v[0].kind.as_str(), v[0].online), ("AC", "Mains", Some(true)));
        assert_eq!((v[1].status.as_deref(), v[1].percent), (Some("Discharging"), Some(81)));
        assert!(power(Path::new("/nonexistent-tapkvm")).is_empty());
    }

    /// One SMBIOS type 17 structure (0x28 bytes) with its strings.
    fn dimm(size: u16, ext_mb: u32, strings: &[&str]) -> Vec<u8> {
        let mut b = vec![0u8; 0x28];
        (b[0], b[1]) = (17, 0x28);
        b[0x0c..0x0e].copy_from_slice(&size.to_le_bytes());
        (b[0x10], b[0x12]) = (1, 0x22); // locator = string 1, DDR5
        b[0x15..0x17].copy_from_slice(&5600u16.to_le_bytes());
        (b[0x17], b[0x18], b[0x1a]) = (2, 3, 4);
        b[0x1c..0x20].copy_from_slice(&ext_mb.to_le_bytes());
        if strings.is_empty() {
            b.extend([0, 0]);
        } else {
            for s in strings {
                b.extend(s.as_bytes());
                b.push(0);
            }
            b.push(0);
        }
        b
    }

    #[test]
    fn memory_modules_from_a_raw_smbios_table() {
        let mut t = vec![0u8, 4, 0, 0, 0, 0]; // a type 0 structure without strings
        t.extend(dimm(16384, 0, &["DIMM_A1", "Kingston", "1A2B3C4D", "KF556C36-16"]));
        t.extend(dimm(0, 0, &["DIMM_A2"])); // empty slot
        t.extend(dimm(0x7fff, 65536, &["DIMM_B1", "Unknown", "Not Specified", "P"]));
        t.extend([127, 4, 0, 0, 0, 0]);
        let v = memory_modules(&t, true);
        assert_eq!(v.len(), 2, "{v:?}");
        assert_eq!((v[0].slot.as_str(), v[0].size_mb, v[0].kind, v[0].speed_mhz), ("DIMM_A1", 16384, Some("DDR5"), Some(5600)));
        assert_eq!(
            (v[0].maker.as_deref(), v[0].serial.as_deref(), v[0].part.as_deref()),
            (Some("Kingston"), Some("1A2B3C4D"), Some("KF556C36-16"))
        );
        assert_eq!((v[1].size_mb, v[1].maker.as_deref()), (65536, None), "the extended size; placeholder words are not names");
        assert!(memory_modules(&t, false).iter().all(|m| m.serial.is_none()));
        // Damaged tables: whatever they hold, no panic and no endless loop.
        for cut in 0..t.len() {
            let _ = memory_modules(&t[..cut], true);
        }
        assert!(memory_modules(&[17, 0, 0, 0, 0, 0], true).is_empty());
        assert!(memory_modules(&[], true).is_empty());
    }

    #[test]
    fn the_root_helpers_answer_is_merged_and_serials_stay_hidden() {
        let root = serde_json::json!({ "memory_modules": [{ "slot": "A1", "size_mb": 8192, "serial": "XYZ" }], "serial": "PC123" });
        let mut inv = serde_json::json!({ "firmware": { "serial": null } });
        merge_root(&mut inv, root.clone(), true);
        assert_eq!((inv["memory_modules"][0]["serial"].as_str(), inv["firmware"]["serial"].as_str()), (Some("XYZ"), Some("PC123")));
        let mut inv = serde_json::json!({ "firmware": { "serial": null } });
        merge_root(&mut inv, root, false);
        assert!(inv["memory_modules"][0]["serial"].is_null() && inv["firmware"]["serial"].is_null());
        assert_eq!(inv["memory_modules"][0]["size_mb"], 8192, "the size is not an identifier");
        let mut inv = serde_json::json!({ "firmware": { "serial": "board" } });
        merge_root(&mut inv, serde_json::json!({ "memory_modules": [], "serial": "PC123" }), true);
        assert_eq!(inv["firmware"]["serial"], "board", "a board's own serial number is kept");
    }

    #[test]
    fn hardware_changes_are_found_and_their_words_hold_no_identifier() {
        let inv = |disk_serial: &str, extra: bool| {
            let mut v = serde_json::json!({
                "interfaces": [
                    { "name": "wlan0", "kind": "Wi-Fi", "mac": "b8:27:eb:00:11:22" },
                    { "name": "veth1a2b", "kind": "virtual", "mac": "aa:bb:cc:00:00:01" },
                    { "name": "docker0", "kind": "bridge", "mac": "aa:bb:cc:00:00:02" },
                ],
                "bluetooth": [{ "name": "hci0", "address": "B8:27:EB:00:11:23" }],
                "disks": [{ "name": "mmcblk0", "kind": "SD card", "model": "SC16G", "serial": disk_serial, "size_bytes": 15931539456u64 }],
                "pci": [], "capture": [{ "name": "video0", "label": "unicam-image" }], "sound": [{ "id": "tc358743", "driver": "simple-card" }],
            });
            if extra {
                v["interfaces"]
                    .as_array_mut()
                    .unwrap()
                    .push(serde_json::json!({ "name": "eth0", "kind": "USB network adapter", "mac": "00:e0:4c:00:00:01" }));
            }
            v
        };
        let a = parts(&inv("0x1111", false));
        assert_eq!(a.len(), 5, "virtual interfaces and bridges are not watched: {a:?}");
        assert!(a.values().all(|w| !w.contains("b8:27") && !w.contains("0x1111") && !w.contains("B8:27")), "{a:?}");
        assert_eq!(changes(&a, &a), (vec![], vec![]));
        let (added, removed) = changes(&a, &parts(&inv("0x1111", true)));
        assert_eq!((added, removed), (vec!["network interface eth0 (USB network adapter)".to_string()], vec![]));
        let (added, removed) = changes(&a, &parts(&inv("0x2222", false)));
        assert_eq!(added, removed, "a swapped card of the same model: one gone, one appeared");
        assert_eq!(added, ["disk mmcblk0 (SD card, SC16G, 15.9 GB)"]);
    }

    #[test]
    fn the_inventory_of_this_machine_can_be_collected() {
        let v = collect(false);
        for k in [
            "system",
            "interfaces",
            "bluetooth",
            "disks",
            "pci",
            "usb",
            "sensors",
            "firmware",
            "cpu_clock",
            "capture",
            "sound",
            "power",
            "memory_modules",
        ] {
            assert!(!v[k].is_null(), "{k}");
        }
        assert_eq!(v["ids_shown"], false);
        let text = v.to_string();
        assert!(!text.contains("\"mac\":\""), "no hardware address leaks to viewers: {text}");
    }
}
