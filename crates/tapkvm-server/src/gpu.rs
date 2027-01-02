//! The video hardware of this machine and why a part of it cannot encode: no driver,
//! no permission, a missing plugin or library. Pure readers of `/sys`, `/proc` and
//! `/dev` below a root folder, so tests use a tree of their own.
//!
//! TapKVM never installs a graphics driver. It names what is missing, and the admin
//! decides.

use crate::pipeline::Encoder;
use serde::Serialize;
use std::path::Path;

const NVIDIA: u16 = 0x10de;
const AMD: u16 = 0x1002;
const INTEL: u16 = 0x8086;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gpu {
    /// The PCI address.
    pub slot: String,
    pub vendor: u16,
    pub device: u16,
    /// The kernel driver, "" without one.
    pub driver: String,
    /// `/dev/dri/renderD128`, if the driver made one.
    pub node: Option<String>,
    /// May this process use the node?
    pub allowed: bool,
    /// Its name in the system's `pci.ids`: `Navi 24 [Radeon RX 6400/6500 XT/6500M]`.
    pub model: Option<String>,
}

impl Gpu {
    /// One line for the log.
    pub fn for_log(&self) -> String {
        let driver = if self.driver.is_empty() { "no driver" } else { &self.driver };
        format!("{} ({:04x}:{:04x}, {driver}, {})", self.name(), self.vendor, self.device, self.node.as_deref().unwrap_or("no render node"))
    }
}

/// Navi 24: the only Radeon since 2012 that decodes H.264 and has no encoder.
const NO_ENCODER: [u16; 5] = [0x7421, 0x7422, 0x7423, 0x7424, 0x743f];

impl Gpu {
    pub fn name(&self) -> String {
        let maker = match self.vendor {
            NVIDIA => "NVIDIA",
            AMD => "AMD",
            INTEL => "Intel",
            _ => "Other",
        };
        match &self.model {
            Some(model) => format!("{maker} {model}"),
            None => format!("{maker} graphics {:04x}:{:04x}", self.vendor, self.device),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    pub gpus: Vec<Gpu>,
    /// The chip names of the device tree (`rockchip,rk3588`).
    pub chips: Vec<String>,
    /// `/dev/mpp_service`, the encoder driver of Rockchip's own kernels.
    pub mpp: bool,
    /// `/dev/nvidiactl`, which the NVIDIA libraries need.
    pub nvidiactl: bool,
    /// The processor and the versions of the drivers: another text, another speed.
    pub versions: String,
}

fn text(p: &Path) -> String {
    std::fs::read_to_string(p).unwrap_or_default().trim().to_string()
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> =
        std::fs::read_dir(dir).map(|r| r.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect()).unwrap_or_default();
    v.sort();
    v
}

fn may_use(p: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        // SAFETY: the path is a NUL-terminated string that lives during the call.
        std::ffi::CString::new(p.as_os_str().as_bytes()).is_ok_and(|c| unsafe { libc::access(c.as_ptr(), libc::R_OK | libc::W_OK) } == 0)
    }
    #[cfg(not(unix))]
    {
        p.exists()
    }
}

/// The VA drivers and when they were installed: Mesa has no version in `/sys`.
fn va_drivers(root: &Path) -> String {
    let mut out = String::new();
    for dir in ["usr/lib/x86_64-linux-gnu/dri", "usr/lib64/dri", "usr/lib/dri"] {
        for n in names(&root.join(dir)).iter().filter(|n| n.ends_with("_drv_video.so")) {
            if let Ok(m) = std::fs::metadata(root.join(dir).join(n)) {
                let at = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
                out.push_str(&format!("{n} {} {at};", m.len()));
            }
        }
    }
    out
}

impl Facts {
    pub fn read(root: &Path) -> Self {
        let pci = root.join("sys/bus/pci/devices");
        let mut gpus = vec![];
        for slot in names(&pci) {
            let d = pci.join(&slot);
            let hex = |f: &str| u32::from_str_radix(text(&d.join(f)).trim_start_matches("0x"), 16).unwrap_or(0);
            if hex("class") >> 16 != 3 {
                continue; // not a display controller
            }
            let node = names(&d.join("drm")).into_iter().find(|n| n.starts_with("renderD")).map(|n| format!("/dev/dri/{n}"));
            gpus.push(Gpu {
                vendor: hex("vendor") as u16,
                device: hex("device") as u16,
                driver: std::fs::read_link(d.join("driver"))
                    .ok()
                    .and_then(|l| l.file_name().map(|n| n.to_string_lossy().into_owned()))
                    .unwrap_or_default(),
                allowed: node.as_deref().is_some_and(|n| may_use(&root.join(n.trim_start_matches('/')))),
                node,
                slot,
                model: None,
            });
        }
        if !gpus.is_empty() {
            let ids = crate::hwinfo::PCI_IDS.iter().map(|p| root.join(p.trim_start_matches('/'))).find_map(|p| std::fs::read(p).ok());
            let wanted: Vec<_> = gpus.iter().map(|g| (u32::from(g.vendor), u32::from(g.device))).collect();
            let known = crate::hwinfo::pci_names(&String::from_utf8_lossy(&ids.unwrap_or_default()), &wanted);
            for (g, id) in gpus.iter_mut().zip(wanted) {
                g.model = known.get(&id).and_then(|n| n.1.clone());
            }
        }
        let cpu = text(&root.join("proc/cpuinfo"));
        let model = cpu.lines().find_map(|l| l.strip_prefix("model name")).unwrap_or_default();
        let threads = cpu.lines().filter(|l| l.starts_with("processor")).count();
        Facts {
            chips: text(&root.join("proc/device-tree/compatible")).split('\0').filter(|s| !s.is_empty()).map(String::from).collect(),
            mpp: root.join("dev/mpp_service").exists(),
            nvidiactl: root.join("dev/nvidiactl").exists(),
            versions: format!(
                "cpu{model} x{threads} | kernel {} | nvidia {} | va {} | gpus {}",
                text(&root.join("proc/sys/kernel/osrelease")),
                text(&root.join("sys/module/nvidia/version")),
                va_drivers(root),
                gpus.iter().map(|g| format!("{} {:04x}:{:04x} {}", g.slot, g.vendor, g.device, g.driver)).collect::<Vec<_>>().join(", ")
            ),
            gpus,
        }
    }
}

/// Hardware that cannot encode here, and what the admin can do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Missing {
    pub name: String,
    pub reason: String,
}

/// What GStreamer has on this machine.
pub struct Found<'a> {
    /// The kinds of encoder with an element.
    pub encoders: &'a [Encoder],
    /// The render nodes that have an encoder.
    pub nodes: &'a [String],
    /// Is this GStreamer plugin installed?
    pub plugin: &'a dyn Fn(&str) -> bool,
    /// `apt`, `dnf`, `pacman`: which package names to show.
    pub packages: &'a str,
}

/// The package that has a part, in the names of the distribution.
pub fn package(manager: &str, part: &str) -> &'static str {
    match (manager, part) {
        ("apt", "x264") => "gstreamer1.0-plugins-ugly",
        ("dnf", "x264") => "gstreamer1-plugin-openh264",
        ("pacman", "x264") => "gst-plugins-ugly",
        ("apt", "nvcodec" | "va") => "gstreamer1.0-plugins-bad",
        ("dnf", "nvcodec" | "va") => "gstreamer1-plugins-bad-free",
        ("pacman", "va") => "gst-plugin-va",
        ("pacman", "nvcodec") => "gst-plugins-bad",
        ("apt", "amd") => "mesa-va-drivers",
        ("dnf", "amd") => "mesa-va-drivers-freeworld from RPM Fusion",
        ("pacman", "amd") => "mesa",
        ("apt", "intel") => "intel-media-va-driver or intel-media-va-driver-non-free",
        ("dnf", "intel") => "intel-media-driver from RPM Fusion",
        ("pacman", "intel") => "intel-media-driver",
        ("apt", "nvenc") => "libnvidia-encode1",
        ("dnf", "nvenc") => "xorg-x11-drv-nvidia-cuda-libs from RPM Fusion",
        ("pacman", "nvenc") => "nvidia-utils",
        (_, "x264") => "the ugly plugins of GStreamer",
        (_, "nvcodec" | "va") => "the bad plugins of GStreamer",
        (_, "nvenc") => "the NVENC library of the NVIDIA driver",
        _ => "the VA-API driver for this GPU",
    }
}

/// Why each GPU without an encoder has none. `pc`: say it too if there is no GPU at all.
pub fn missing(f: &Facts, found: &Found, pc: bool) -> Vec<Missing> {
    let mut out: Vec<Missing> =
        f.gpus.iter().filter_map(|g| gpu_reason(g, f, found).map(|reason| Missing { name: g.name(), reason })).collect();
    if pc && f.gpus.is_empty() {
        out.push(Missing {
            name: "Graphics chip".into(),
            reason: "This computer shows no graphics chip. The processor encodes the video.".into(),
        });
    }
    let chip = |maker: &str| f.chips.iter().any(|c| c.starts_with(maker));
    if chip("rockchip,") && !found.encoders.contains(&Encoder::Mpp) {
        let reason = if f.mpp {
            "The kernel has the encoder driver, but GStreamer has no mpph264enc. Install the Rockchip plugin of the board maker (gstreamer1.0-rockchip1)."
        } else {
            "/dev/mpp_service is missing: this kernel has no driver for the video encoder. The system image of the board maker has one."
        };
        out.push(Missing { name: "Rockchip video encoder".into(), reason: reason.into() });
    }
    if chip("nvidia,tegra") && !found.encoders.contains(&Encoder::Jetson) {
        out.push(Missing {
            name: "NVIDIA Jetson video encoder".into(),
            reason: "GStreamer has no nvv4l2h264enc. NVIDIA JetPack has it. The Orin Nano has no video encoder.".into(),
        });
    }
    out
}

fn gpu_reason(g: &Gpu, f: &Facts, found: &Found) -> Option<String> {
    let install = |part: &str| format!("Install {}.", package(found.packages, part));
    let no_driver = || "The kernel has no driver for this GPU. Install its graphics driver.".to_string();
    match g.vendor {
        NVIDIA => {
            if found.encoders.contains(&Encoder::Nvenc) {
                return None;
            }
            Some(match g.driver.as_str() {
                "" => no_driver(),
                "nvidia" if !f.nvidiactl => {
                    "The NVIDIA driver is loaded, but /dev/nvidiactl is missing. Restart the computer or repair the driver.".into()
                }
                "nvidia" if !(found.plugin)("nvcodec") => {
                    format!("The GStreamer plugin nvcodec is missing. {}", install("nvcodec"))
                }
                "nvidia" => format!("GStreamer finds no NVENC encoder. The GPU has none, or its library is missing. {}", install("nvenc")),
                other => format!("The driver {other} cannot encode video. Install the driver from NVIDIA."),
            })
        }
        AMD | INTEL => {
            let node = match &g.node {
                Some(n) if found.nodes.contains(n) => return None,
                node => node,
            };
            Some(match node {
                _ if g.vendor == AMD && NO_ENCODER.contains(&g.device) => {
                    "This GPU has no video encoder. It only decodes. The processor or another GPU encodes the video.".into()
                }
                _ if g.driver.is_empty() => no_driver(),
                None => format!("The driver {} made no render node in /dev/dri.", g.driver),
                Some(n) if !g.allowed => {
                    format!(
                        "The server has no permission to use {n}. Add its account to the group of this file (usually render) and restart it."
                    )
                }
                Some(_) if !(found.plugin)("va") => format!("The GStreamer plugin va is missing. {}", install("va")),
                Some(_) => format!(
                    "The VA-API driver has no H.264 encoder for this GPU, or it is not installed. {}",
                    install(if g.vendor == AMD { "amd" } else { "intel" })
                ),
            })
        }
        // Another maker: its VA-API encoder can work too.
        _ if g.node.as_ref().is_some_and(|n| found.nodes.contains(n)) => None,
        _ => Some("TapKVM knows no video encoder in this graphics chip.".into()),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    /// A PCI display device in a tree that stands in for `/`.
    pub fn add_gpu(root: &Path, slot: &str, vendor: u16, device: u16, driver: &str, node: Option<&str>) {
        let d = root.join("sys/bus/pci/devices").join(slot);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("class"), "0x030000\n").unwrap();
        std::fs::write(d.join("vendor"), format!("0x{vendor:04x}\n")).unwrap();
        std::fs::write(d.join("device"), format!("0x{device:04x}\n")).unwrap();
        if !driver.is_empty() {
            symlink(format!("/x/drivers/{driver}"), d.join("driver")).unwrap();
        }
        if let Some(n) = node {
            std::fs::create_dir_all(d.join("drm").join(n)).unwrap();
            std::fs::create_dir_all(d.join("drm/card0")).unwrap();
            std::fs::create_dir_all(root.join("dev/dri")).unwrap();
            std::fs::write(root.join("dev/dri").join(n), "").unwrap();
        }
    }

    pub fn tree(name: &str) -> std::path::PathBuf {
        let root = crate::testtmp::dir(&format!("gpu-{name}"));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    fn why(f: &Facts, encoders: &[Encoder], nodes: &[&str], plugins: &[&str], packages: &str) -> Vec<String> {
        let nodes: Vec<String> = nodes.iter().map(|n| n.to_string()).collect();
        let plugin = |p: &str| plugins.contains(&p);
        missing(f, &Found { encoders, nodes: &nodes, plugin: &plugin, packages }, true).into_iter().map(|m| m.reason).collect()
    }

    /// The page names a GPU as the list of the system does. One GPU can never encode: no package helps.
    #[test]
    fn a_gpu_has_its_name_and_one_without_an_encoder_says_so() {
        let root = tree("names");
        add_gpu(&root, "0000:03:00.0", AMD, 0x743f, "amdgpu", Some("renderD128"));
        add_gpu(&root, "0000:0c:00.0", AMD, 0x15d8, "amdgpu", Some("renderD129"));
        std::fs::create_dir_all(root.join("usr/share/misc")).unwrap();
        let ids = "1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\t743f  Navi 24 [Radeon RX 6400/6500 XT/6500M]\n";
        std::fs::write(root.join("usr/share/misc/pci.ids"), ids).unwrap();
        let f = Facts::read(&root);
        assert_eq!(f.gpus[0].name(), "AMD Navi 24 [Radeon RX 6400/6500 XT/6500M]");
        assert_eq!(f.gpus[1].name(), "AMD graphics 1002:15d8", "not in the list");
        let all = why(&f, &[], &[], &["va"], "apt");
        assert!(all[0].contains("has no video encoder") && !all[0].contains("Install"), "{all:?}");
        assert!(all[1].contains("mesa-va-drivers"), "{all:?}");
    }

    #[test]
    fn a_pc_with_two_gpus_is_read_and_each_has_its_own_reason() {
        let root = tree("two");
        add_gpu(&root, "0000:01:00.0", NVIDIA, 0x2783, "nvidia", Some("renderD129"));
        add_gpu(&root, "0000:0c:00.0", AMD, 0x164e, "amdgpu", Some("renderD128"));
        // Not a display device.
        let other = root.join("sys/bus/pci/devices/0000:02:00.0");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("class"), "0x010802\n").unwrap();
        let f = Facts::read(&root);
        assert_eq!(f.gpus.len(), 2);
        assert_eq!((f.gpus[0].driver.as_str(), f.gpus[0].node.as_deref()), ("nvidia", Some("/dev/dri/renderD129")));
        assert!(f.gpus[1].allowed && f.gpus[1].name() == "AMD graphics 1002:164e");

        let amd = "/dev/dri/renderD128";
        assert!(why(&f, &[Encoder::Nvenc, Encoder::Va], &[amd], &[], "apt").is_empty(), "both work");
        assert!(why(&f, &[Encoder::Va], &[amd], &[], "apt")[0].contains("/dev/nvidiactl is missing"));
        std::fs::write(root.join("dev/nvidiactl"), "").unwrap();
        let f = Facts::read(&root);
        assert!(why(&f, &[Encoder::Va], &[amd], &[], "apt")[0].contains("plugin nvcodec is missing. Install gstreamer1.0-plugins-bad"));
        assert!(why(&f, &[Encoder::Va], &[amd], &["nvcodec"], "apt")[0].contains("libnvidia-encode1"));
        assert!(why(&f, &[Encoder::Va], &[amd], &["nvcodec"], "dnf")[0].contains("xorg-x11-drv-nvidia-cuda-libs"));
        assert!(why(&f, &[Encoder::Nvenc], &[], &[], "pacman")[0].contains("plugin va is missing. Install gst-plugin-va"));
        assert!(why(&f, &[Encoder::Nvenc], &[], &["va"], "dnf")[0].contains("mesa-va-drivers-freeworld"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_driver_node_or_permission_is_named() {
        let root = tree("bad");
        assert!(why(&Facts::read(&root), &[], &[], &[], "apt")[0].contains("no graphics chip"));
        add_gpu(&root, "0000:01:00.0", NVIDIA, 1, "nouveau", Some("renderD129"));
        add_gpu(&root, "0000:02:00.0", NVIDIA, 2, "", None);
        add_gpu(&root, "0000:03:00.0", INTEL, 3, "", None);
        add_gpu(&root, "0000:04:00.0", INTEL, 4, "i915", None);
        add_gpu(&root, "0000:05:00.0", 0x1a03, 5, "ast", None);
        let r = why(&Facts::read(&root), &[Encoder::X264], &[], &["va", "nvcodec"], "apt");
        assert!(r[0].contains("nouveau cannot encode"), "{r:?}");
        assert!(r[1].contains("no driver for this GPU") && r[2].contains("no driver for this GPU"));
        assert!(r[3].contains("no render node") && r[4].contains("knows no video encoder"));

        // A chip of another maker with an encoder that works has nothing missing.
        let root = tree("other");
        add_gpu(&root, "0000:01:00.0", 0x1d17, 0x3a04, "zx", Some("renderD128"));
        let f = Facts::read(&root);
        assert!(why(&f, &[], &[], &["va"], "apt")[0].contains("knows no video encoder"));
        assert!(why(&f, &[Encoder::Va], &["/dev/dri/renderD128"], &["va"], "apt").is_empty());
        let line = f.gpus[0].for_log();
        assert!(line.contains("1d17:3a04, zx, /dev/dri/renderD128"), "{line}");
        let _ = std::fs::remove_dir_all(&root);

        // Root may read each file, so the tests in containers set the field.
        let root = tree("perm");
        add_gpu(&root, "0000:0c:00.0", AMD, 6, "amdgpu", Some("renderD128"));
        std::fs::set_permissions(root.join("dev/dri/renderD128"), std::fs::Permissions::from_mode(0o000)).unwrap();
        let mut f = Facts::read(&root);
        assert_eq!(f.gpus[0].allowed, crate::config::is_root());
        f.gpus[0].allowed = false;
        assert!(why(&f, &[], &[], &["va"], "apt")[0].contains("no permission to use /dev/dri/renderD128"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn rockchip_and_jetson_say_what_the_image_lacks() {
        let root = tree("arm");
        std::fs::create_dir_all(root.join("proc/device-tree")).unwrap();
        std::fs::write(root.join("proc/device-tree/compatible"), "radxa,rock-5b\0rockchip,rk3588\0").unwrap();
        let none = |_: &str| false;
        let reasons = |f: &Facts, e: &[Encoder]| missing(f, &Found { encoders: e, nodes: &[], plugin: &none, packages: "apt" }, false);
        let r = reasons(&Facts::read(&root), &[Encoder::X264]);
        assert!(r.len() == 1 && r[0].reason.contains("/dev/mpp_service is missing"), "{r:?}");
        std::fs::create_dir_all(root.join("dev")).unwrap();
        std::fs::write(root.join("dev/mpp_service"), "").unwrap();
        assert!(reasons(&Facts::read(&root), &[])[0].reason.contains("gstreamer1.0-rockchip1"));
        assert!(reasons(&Facts::read(&root), &[Encoder::Mpp]).is_empty());
        std::fs::write(root.join("proc/device-tree/compatible"), "nvidia,p3767-0000\0nvidia,tegra234\0").unwrap();
        assert!(reasons(&Facts::read(&root), &[])[0].reason.contains("JetPack"));
        assert!(reasons(&Facts::read(&root), &[Encoder::Jetson]).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn another_driver_or_processor_is_another_version_text() {
        let root = tree("versions");
        let v = |root: &Path| Facts::read(root).versions;
        let first = v(&root);
        std::fs::create_dir_all(root.join("sys/module/nvidia")).unwrap();
        std::fs::write(root.join("sys/module/nvidia/version"), "595.10\n").unwrap();
        let second = v(&root);
        std::fs::create_dir_all(root.join("proc")).unwrap();
        std::fs::write(root.join("proc/cpuinfo"), "processor\t: 0\nmodel name\t: Fast 9000\nprocessor\t: 1\n").unwrap();
        let third = v(&root);
        std::fs::create_dir_all(root.join("usr/lib64/dri")).unwrap();
        std::fs::write(root.join("usr/lib64/dri/radeonsi_drv_video.so"), "x").unwrap();
        assert!(first != second && second != third && third != v(&root), "{third}");
        assert!(third.contains("Fast 9000 x2") && third.contains("595.10"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
