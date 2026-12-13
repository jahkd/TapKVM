//! The CPU temperature on any board (D134).
//!
//! `thermal_zone0` is the CPU on a Raspberry Pi, but on a PC it is often the
//! ACPI zone (or missing) and on other SoCs a GPU, NPU or battery zone. The
//! zone is picked by its `type`, the CPU's first; then the CPU sensors of
//! hwmon (Intel coretemp, AMD k10temp/zenpower); then any zone.

use std::path::Path;

/// Thermal zone types that are the CPU, best first.
const CPU_ZONES: &[&str] = &[
    "cpu-thermal",
    "cpu_thermal",
    "x86_pkg_temp",
    "soc-thermal",
    "soc_thermal",
    "cpu0-thermal",
    "cpu0_thermal",
    "bigcore0-thermal",
    "littlecore-thermal",
    "cpu",
    "cpu-thermal-0",
    "package-thermal",
];
/// hwmon chips that are the CPU.
const CPU_HWMON: &[&str] = &["coretemp", "k10temp", "zenpower", "cpu_thermal", "soc_thermal"];

fn read_milli(p: &Path) -> Option<f32> {
    let t: f32 = std::fs::read_to_string(p).ok()?.trim().parse().ok()?;
    // Some drivers report degrees, most millidegrees.
    let c = if t.abs() > 1000.0 { t / 1000.0 } else { t };
    (-40.0..=150.0).contains(&c).then_some(c)
}

/// The CPU temperature in °C, from `sys` (normally `/sys/class`).
pub fn cpu_temp_in(sys: &Path) -> Option<f32> {
    let mut zones: Vec<(usize, std::path::PathBuf)> = std::fs::read_dir(sys.join("thermal"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("thermal_zone"))
        .filter_map(|e| {
            let ty = std::fs::read_to_string(e.path().join("type")).ok()?.trim().to_lowercase();
            let rank = CPU_ZONES.iter().position(|z| *z == ty).unwrap_or(usize::MAX - 1);
            let rank = if rank == usize::MAX - 1 && ty == "acpitz" { usize::MAX } else { rank };
            Some((rank, e.path()))
        })
        .collect();
    zones.sort();
    let best_zone = zones.first().cloned();
    if let Some((rank, p)) = &best_zone
        && *rank < CPU_ZONES.len()
        && let Some(t) = read_milli(&p.join("temp"))
    {
        return Some(t);
    }
    // hwmon CPU sensors (PCs often have no CPU thermal zone).
    let mut hw: Vec<_> = std::fs::read_dir(sys.join("hwmon")).into_iter().flatten().flatten().map(|e| e.path()).collect();
    hw.sort();
    for h in hw {
        let name = std::fs::read_to_string(h.join("name")).unwrap_or_default().trim().to_lowercase();
        if CPU_HWMON.contains(&name.as_str())
            && let Some(t) = read_milli(&h.join("temp1_input"))
        {
            return Some(t);
        }
    }
    // Anything at all (an unknown zone type is better than nothing).
    zones.iter().find_map(|(_, p)| read_milli(&p.join("temp")))
}

pub fn cpu_temp() -> Option<f32> {
    cpu_temp_in(Path::new("/sys/class"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zone(sys: &Path, n: usize, ty: &str, milli: &str) {
        let d = sys.join(format!("thermal/thermal_zone{n}"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("type"), format!("{ty}\n")).unwrap();
        std::fs::write(d.join("temp"), format!("{milli}\n")).unwrap();
    }
    fn hwmon(sys: &Path, n: usize, name: &str, milli: &str) {
        let d = sys.join(format!("hwmon/hwmon{n}"));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("name"), format!("{name}\n")).unwrap();
        std::fs::write(d.join("temp1_input"), format!("{milli}\n")).unwrap();
    }

    #[test]
    fn the_cpu_zone_wins_over_zone0_and_acpi() {
        let d = crate::testtmp::dir("thermal-a");
        // A Rockchip-like board: zone0 is the SoC package, zone1 the big cores, zone2 the GPU.
        zone(&d, 0, "gpu-thermal", "40000");
        zone(&d, 1, "bigcore0-thermal", "55500");
        zone(&d, 2, "soc-thermal", "50000");
        assert_eq!(cpu_temp_in(&d), Some(50.0), "soc-thermal ranks above bigcore0");
        let _ = std::fs::remove_dir_all(&d);
        // A PC: only ACPI zones, and coretemp in hwmon.
        let d = crate::testtmp::dir("thermal-b");
        zone(&d, 0, "acpitz", "27800");
        hwmon(&d, 0, "nvme", "38000");
        hwmon(&d, 1, "coretemp", "61000");
        assert_eq!(cpu_temp_in(&d), Some(61.0));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_pi_unknown_zones_and_nothing_at_all() {
        let d = crate::testtmp::dir("thermal-c");
        zone(&d, 0, "cpu-thermal", "64250");
        assert_eq!(cpu_temp_in(&d), Some(64.25));
        let _ = std::fs::remove_dir_all(&d);
        let d = crate::testtmp::dir("thermal-d");
        zone(&d, 0, "mystery", "45000");
        assert_eq!(cpu_temp_in(&d), Some(45.0), "an unknown zone is better than none");
        zone(&d, 1, "broken", "not a number");
        assert_eq!(cpu_temp_in(&d), Some(45.0));
        let _ = std::fs::remove_dir_all(&d);
        let d = crate::testtmp::dir("thermal-e");
        assert_eq!(cpu_temp_in(&d), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
