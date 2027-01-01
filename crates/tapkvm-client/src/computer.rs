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
