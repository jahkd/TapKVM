//! What this computer is, in words for the details of a viewer on the box (D259).
//! No names of persons, of the computer or of its networks.

use std::sync::OnceLock;

/// `Ubuntu 26.04 LTS, x86_64, 16 processor cores`
pub fn words() -> &'static str {
    static WORDS: OnceLock<String> = OnceLock::new();
    WORDS.get_or_init(|| {
        let cores = std::thread::available_parallelism().map_or(0, |n| n.get());
        line(system().as_deref(), std::env::consts::OS, std::env::consts::ARCH, cores)
    })
}

static GRAPHICS: OnceLock<String> = OnceLock::new();

/// The start of the app says which graphics chips the system has: `(name, maker and model, only OpenGL)`.
pub fn graphics_are(chips: &[(String, (u32, u32), bool)]) {
    let _ = GRAPHICS.set(chip_names(chips));
}

/// `AMD Radeon RX 580, Intel UHD Graphics 630`. Empty: not known.
pub fn graphics() -> &'static str {
    GRAPHICS.get().map_or("", String::as_str)
}

/// Each chip once: the system names it again for each interface. OpenGL names it with its driver,
/// so that name is only for a system without another one.
fn chip_names(chips: &[(String, (u32, u32), bool)]) -> String {
    let gl = chips.iter().all(|c| c.2);
    let mut seen = vec![];
    let mut out: Vec<&str> = vec![];
    for (name, id, only_gl) in chips {
        // A driver adds its own name: `AMD Radeon Graphics (RADV RAPHAEL_MENDOCINO)`.
        let name = name.split(" (").next().unwrap_or(name).trim();
        if *only_gl == gl && !name.is_empty() && !seen.contains(id) {
            seen.push(*id);
            out.push(name);
        }
    }
    out.join(", ").chars().filter(|c| !c.is_control()).take(120).collect()
}

fn line(system: Option<&str>, os: &str, arch: &str, cores: usize) -> String {
    let os = match os {
        "linux" => "Linux",
        "macos" => "macOS",
        "windows" => "Windows",
        other => other,
    };
    format!("{}, {arch}, {cores} processor cores", system.unwrap_or(os))
}

/// The name of the distribution in the text of `os-release`.
#[cfg(any(target_os = "linux", test))]
fn distribution(text: &str) -> Option<String> {
    let name = text.lines().find_map(|l| l.strip_prefix("PRETTY_NAME="))?.trim().trim_matches(['"', '\'']);
    (!name.is_empty()).then(|| name.to_string())
}

/// The version in the text of SystemVersion.plist.
#[cfg(any(target_os = "macos", test))]
fn mac_version(text: &str) -> Option<String> {
    let (_, after) = text.split_once("<key>ProductVersion</key>")?;
    let (version, _) = after.split_once("<string>")?.1.split_once("</string>")?;
    Some(format!("macOS {}", version.trim()))
}

#[cfg(target_os = "linux")]
fn system() -> Option<String> {
    distribution(&std::fs::read_to_string("/etc/os-release").ok()?)
}

#[cfg(target_os = "macos")]
fn system() -> Option<String> {
    mac_version(&std::fs::read_to_string("/System/Library/CoreServices/SystemVersion.plist").ok()?)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn system() -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_graphics_chip_has_its_name_once() {
        let chip = |name: &str, id, gl| (name.to_string(), id, gl);
        let two = [
            chip("NVIDIA GeForce GTX 1050", (0x10de, 1), false),
            chip("AMD Radeon Graphics (RADV RAVEN)", (0x1002, 2), false),
            chip("AMD Radeon(TM) Graphics", (0x1002, 2), false),
            chip("AMD Radeon Graphics (radeonsi, raven, LLVM 21)", (0, 0), true),
        ];
        assert_eq!(chip_names(&two), "NVIDIA GeForce GTX 1050, AMD Radeon Graphics");
        assert_eq!(chip_names(&two[3..]), "AMD Radeon Graphics", "only OpenGL");
        assert_eq!(chip_names(&[]), "");
        let long = chip_names(&[chip(&"x\n".repeat(200), (1, 1), false)]);
        assert!(long.len() == 120 && !long.contains('\n'), "{long}");
    }

    #[test]
    fn the_system_has_its_name_and_version() {
        assert_eq!(distribution("NAME=\"Debian\"\nPRETTY_NAME=\"Debian GNU/Linux 13\"\n").as_deref(), Some("Debian GNU/Linux 13"));
        assert_eq!(distribution("PRETTY_NAME=\"\"\n"), None);
        let plist = "<key>ProductName</key><string>macOS</string>\n<key>ProductVersion</key>\n\t<string>27.1</string>";
        assert_eq!(mac_version(plist).as_deref(), Some("macOS 27.1"));
        assert_eq!(mac_version("nothing"), None);
        assert_eq!(line(Some("Debian 13"), "linux", "x86_64", 8), "Debian 13, x86_64, 8 processor cores");
        assert_eq!(line(None, "windows", "x86_64", 4), "Windows, x86_64, 4 processor cores");
    }
}
