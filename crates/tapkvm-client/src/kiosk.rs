//! A screen that only shows the box, on every desktop (D131):
//!
//! ```text
//! tapkvm-client kiosk enable [SERVER]   # full-screen whenever you are logged in, restarted if it stops
//! tapkvm-client kiosk disable
//! tapkvm-client kiosk status
//! tapkvm-client kiosk run [SERVER]      # what the system starts (Windows)
//! ```
//!
//! Each system keeps it running its own way:
//! * **Linux:** `tapkvm-viewer-kiosk` (packaging/viewer/): a service of the
//!   login user, hardware decoding first. This command hands over to it.
//! * **macOS:** a LaunchAgent (`~/Library/LaunchAgents/org.tapkvm.viewer-kiosk.plist`)
//!   that runs `play --fullscreen` at login and keeps it alive.
//! * **Windows:** an entry under "Run" for the current user that starts
//!   `kiosk run`, which starts `play --fullscreen` again whenever it ends.
//!
//! Everything that builds a file or a command line is a plain function, so it
//! is compiled and tested on every system; only running the system's own
//! tools (`launchctl`, `reg`) happens on that system.

use anyhow::{Context, bail};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub const MAC_LABEL: &str = "org.tapkvm.viewer-kiosk";
pub const WIN_RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
pub const WIN_RUN_NAME: &str = "TapKVMKiosk";
/// Seconds between the viewer ending and its next start.
pub const RESTART_SECS: u64 = 3;

/// A server name ends up in a property list, a registry value and a command
/// line: only what an address or a saved name is made of.
pub fn valid_server(s: &str) -> bool {
    !s.is_empty() && s.len() <= 255 && !s.starts_with('-') && s.chars().all(|c| c.is_ascii_alphanumeric() || ".:_-".contains(c))
}

fn xml(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// macOS: the LaunchAgent's file.
pub fn mac_plist_path(home: &Path) -> PathBuf {
    home.join("Library/LaunchAgents").join(format!("{MAC_LABEL}.plist"))
}

/// macOS: the LaunchAgent. `Aqua` = only in a desktop session; `KeepAlive`
/// starts it again when it fails (not after Quit, D133), `ThrottleInterval`
/// not faster than every 3 s.
pub fn mac_plist(exe: &Path, server: Option<&str>) -> String {
    let mut args = vec![exe.display().to_string(), "play".into(), "--fullscreen".into()];
    args.extend(server.map(str::to_string));
    let args: String = args.iter().map(|a| format!("        <string>{}</string>\n", xml(a))).collect();
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>{MAC_LABEL}</string>
    <key>ProgramArguments</key>
    <array>
{args}    </array>
    <key>RunAtLoad</key>
    <true/>
    <key>KeepAlive</key>
    <dict>
        <key>SuccessfulExit</key>
        <false/>
    </dict>
    <key>ThrottleInterval</key>
    <integer>{RESTART_SECS}</integer>
    <key>LimitLoadToSessionType</key>
    <string>Aqua</string>
    <key>ProcessType</key>
    <string>Interactive</string>
</dict>
</plist>
"#
    )
}

/// Windows: the command stored under "Run".
pub fn win_run_value(exe: &Path, server: Option<&str>) -> String {
    let mut v = format!("\"{}\" kiosk run", exe.display());
    if let Some(s) = server {
        v.push(' ');
        v.push_str(s);
    }
    v
}

/// Windows: `reg` arguments that add or remove the entry.
pub fn win_reg_args(value: Option<&str>) -> Vec<String> {
    match value {
        Some(v) => ["add", WIN_RUN_KEY, "/v", WIN_RUN_NAME, "/t", "REG_SZ", "/d", v, "/f"].map(String::from).to_vec(),
        None => ["delete", WIN_RUN_KEY, "/v", WIN_RUN_NAME, "/f"].map(String::from).to_vec(),
    }
}

/// Linux: where the launcher is (the package's or the deploy script's).
pub fn linux_launcher() -> Option<PathBuf> {
    ["/usr/bin/tapkvm-viewer-kiosk", "/usr/local/bin/tapkvm-viewer-kiosk"].iter().map(PathBuf::from).find(|p| p.is_file())
}

/// A file whose presence tells a running `kiosk run` to stop after the viewer ends (Windows).
fn stop_marker() -> PathBuf {
    crate::config::path().with_file_name("kiosk.stop")
}

fn ok(cmd: &mut Command) -> bool {
    cmd.output().map(|o| o.status.success()).unwrap_or(false)
}

fn home() -> anyhow::Result<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).context("HOME is not set")
}

fn mac_uid() -> String {
    Command::new("id").arg("-u").output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

pub fn run(action: &str, server: Option<&str>) -> anyhow::Result<()> {
    if let Some(s) = server
        && !valid_server(s)
    {
        bail!("'{s}' is not a server name or address");
    }
    let exe = std::env::current_exe().context("cannot tell where this program is")?;
    match action {
        "enable" | "disable" | "status" | "run" => {}
        _ => bail!("kiosk: enable, disable, status or run (see --help)"),
    }
    if cfg!(target_os = "linux") {
        let Some(launcher) = linux_launcher() else {
            bail!("tapkvm-viewer-kiosk is not installed: install the tapkvm-viewer package, or use scripts/deploy-viewer.sh --kiosk");
        };
        let mut c = Command::new(launcher);
        if action != "run" {
            c.arg(action);
        }
        c.args(server);
        let st = c.status().context("cannot start tapkvm-viewer-kiosk")?;
        std::process::exit(st.code().unwrap_or(1));
    }
    if cfg!(target_os = "macos") {
        let plist = mac_plist_path(&home()?);
        let domain = format!("gui/{}", mac_uid());
        return match action {
            "enable" => {
                std::fs::create_dir_all(plist.parent().unwrap())?;
                // Loaded already (an earlier enable): unload first, so the new file is the one used.
                let _ = Command::new("launchctl").args(["bootout", &format!("{domain}/{MAC_LABEL}")]).output();
                std::fs::write(&plist, mac_plist(&exe, server)).with_context(|| format!("cannot write {}", plist.display()))?;
                if !ok(Command::new("launchctl").args(["bootstrap", &domain]).arg(&plist))
                    && !ok(Command::new("launchctl").args(["load", "-w"]).arg(&plist))
                {
                    bail!("launchctl could not load {} (run this in the desktop session of the user who is logged in)", plist.display());
                }
                println!("kiosk: on. The viewer plays full-screen now and whenever you log in; it starts again if it stops.");
                Ok(())
            }
            "disable" => {
                if !ok(Command::new("launchctl").args(["bootout", &format!("{domain}/{MAC_LABEL}")])) {
                    let _ = Command::new("launchctl").args(["unload", "-w"]).arg(&plist).output();
                }
                let _ = std::fs::remove_file(&plist);
                println!("kiosk: off");
                Ok(())
            }
            "status" => {
                let on = plist.is_file();
                let running = on && ok(Command::new("launchctl").args(["print", &format!("{domain}/{MAC_LABEL}")]));
                println!(
                    "{}",
                    if !on {
                        "off"
                    } else if running {
                        "on, loaded"
                    } else {
                        "on, starts at the next login"
                    }
                );
                Ok(())
            }
            // launchd runs `play --fullscreen` itself; this is the same thing by hand.
            _ => supervise(&exe, server),
        };
    }
    if cfg!(windows) {
        return match action {
            "enable" => {
                let _ = std::fs::remove_file(stop_marker());
                let value = win_run_value(&exe, server);
                if !ok(Command::new("reg").args(win_reg_args(Some(&value)))) {
                    bail!("could not add the start entry for this user (reg add {WIN_RUN_KEY})");
                }
                let mut c = Command::new(&exe);
                c.args(["kiosk", "run"]).args(server);
                c.spawn().context("the start entry is saved, but the viewer could not be started now")?;
                println!("kiosk: on. The viewer plays full-screen now and whenever you sign in; it starts again if it stops.");
                Ok(())
            }
            "disable" => {
                let _ = Command::new("reg").args(win_reg_args(None)).output();
                if let Some(d) = stop_marker().parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                std::fs::write(stop_marker(), b"stop")?;
                println!("kiosk: off. A viewer that is playing now stays until you close it.");
                Ok(())
            }
            "status" => {
                let on = ok(Command::new("reg").args(["query", WIN_RUN_KEY, "/v", WIN_RUN_NAME]));
                println!("{}", if on { "on" } else { "off" });
                Ok(())
            }
            _ => supervise(&exe, server),
        };
    }
    bail!("kiosk is not available on this system")
}

/// Start `play --fullscreen` again whenever it fails, until it quits cleanly
/// (Quit in the viewer, D133) or `disable` leaves its marker.
fn supervise(exe: &Path, server: Option<&str>) -> anyhow::Result<()> {
    let _ = std::fs::remove_file(stop_marker());
    loop {
        let mut c = Command::new(exe);
        c.args(["play", "--fullscreen"]).args(server);
        let st = c.status().context("cannot start the viewer")?;
        if stop_marker().is_file() {
            let _ = std::fs::remove_file(stop_marker());
            return Ok(());
        }
        if st.success() {
            return Ok(()); // Quit: until the next sign-in
        }
        tracing::warn!("the viewer ended ({st}); starting it again in {RESTART_SECS} s");
        std::thread::sleep(Duration::from_secs(RESTART_SECS));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_name_is_an_address_or_a_saved_name_and_nothing_else() {
        for good in ["192.0.2.10", "box.local", "box.local:8443", "living-room_1", "[::1]".trim_matches(['[', ']'])] {
            assert!(valid_server(good), "{good}");
        }
        for bad in ["", "-x", "a b", "a;b", "a\"b", "a<b", "a&b", "$(id)", "a/b", "a\\b", "ä"] {
            assert!(!valid_server(bad), "{bad:?}");
        }
        assert!(!valid_server(&"a".repeat(256)));
    }

    #[test]
    fn the_mac_launch_agent_plays_full_screen_and_stays_alive() {
        let p = mac_plist(Path::new("/Applications/TapKVM.app/Contents/MacOS/tapkvm-client"), Some("box.local"));
        assert!(p.starts_with("<?xml") && p.trim_end().ends_with("</plist>"));
        for must in [
            "<string>org.tapkvm.viewer-kiosk</string>",
            "<string>/Applications/TapKVM.app/Contents/MacOS/tapkvm-client</string>\n        <string>play</string>\n        <string>--fullscreen</string>\n        <string>box.local</string>",
            "<key>KeepAlive</key>\n    <dict>\n        <key>SuccessfulExit</key>\n        <false/>",
            "<key>RunAtLoad</key>\n    <true/>",
            "<key>ThrottleInterval</key>\n    <integer>3</integer>",
            "<string>Aqua</string>",
        ] {
            assert!(p.contains(must), "{must}\n{p}");
        }
        // Balanced, and no server argument when none is given.
        assert_eq!(p.matches("<dict>").count(), p.matches("</dict>").count());
        assert_eq!(p.matches("<array>").count(), 1);
        let none = mac_plist(Path::new("/x/tapkvm-client"), None);
        assert_eq!(none.matches("<string>").count(), p.matches("<string>").count() - 1);
        // A path with a character XML reserves stays one argument.
        assert!(mac_plist(Path::new("/Users/a&b/tapkvm-client"), None).contains("<string>/Users/a&amp;b/tapkvm-client</string>"));
        assert_eq!(mac_plist_path(Path::new("/Users/me")), Path::new("/Users/me/Library/LaunchAgents/org.tapkvm.viewer-kiosk.plist"));
    }

    #[test]
    fn the_windows_start_entry_quotes_the_program_and_runs_the_supervisor() {
        let exe = Path::new(r"C:\Users\Me Too\AppData\Local\Programs\TapKVM\tapkvm-client.exe");
        assert_eq!(win_run_value(exe, None), r#""C:\Users\Me Too\AppData\Local\Programs\TapKVM\tapkvm-client.exe" kiosk run"#);
        assert!(win_run_value(exe, Some("192.0.2.10")).ends_with(r#"" kiosk run 192.0.2.10"#));
        let add = win_reg_args(Some("x"));
        assert_eq!(add[..4], ["add", WIN_RUN_KEY, "/v", WIN_RUN_NAME].map(String::from));
        assert_eq!(add[add.len() - 2..], ["x", "/f"].map(String::from));
        assert_eq!(win_reg_args(None), ["delete", WIN_RUN_KEY, "/v", WIN_RUN_NAME, "/f"].map(String::from));
        assert!(WIN_RUN_KEY.starts_with("HKCU"), "the current user only: no administrator rights");
    }

    #[test]
    fn unknown_actions_and_bad_names_are_refused_before_anything_is_changed() {
        assert!(run("install", None).unwrap_err().to_string().contains("enable, disable, status or run"));
        assert!(run("enable", Some("a;b")).unwrap_err().to_string().contains("not a server name"));
    }
}
