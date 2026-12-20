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
//! * **Linux:** `tapkvm-client-kiosk` (packaging/client/): a service of the
//!   login user, hardware decoding first. This command hands over to it.
//! * **macOS:** a LaunchAgent (`~/Library/LaunchAgents/org.tapkvm.viewer-kiosk.plist`)
//!   that runs `--fullscreen SERVER` at login and keeps it alive.
//! * **Windows:** an entry under "Run" for the current user that starts
//!   `kiosk run`, which starts `--fullscreen SERVER` again whenever it ends.
//!
//! Everything that builds a file or a command line is a plain function, so it
//! is compiled and tested on every system; only running the system's own
//! tools (`launchctl`, `reg`) happens on that system.

use anyhow::{Context, bail};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Kept from 1.0.14 so a Mac set up then is found and turned off by this version.
pub const MAC_LABEL: &str = "org.tapkvm.viewer-kiosk";
pub const WIN_RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
pub const WIN_RUN_NAME: &str = "TapKVMKiosk";
/// Seconds between the client ending and its next start.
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
    let mut args = vec![exe.display().to_string(), "--fullscreen".into()];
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
    // 1.0.14 and before: tapkvm-viewer-kiosk (D144).
    [
        "/usr/bin/tapkvm-client-kiosk",
        "/usr/local/bin/tapkvm-client-kiosk",
        "/usr/bin/tapkvm-viewer-kiosk",
        "/usr/local/bin/tapkvm-viewer-kiosk",
    ]
    .iter()
    .map(PathBuf::from)
    .find(|p| p.is_file())
}

/// A file whose presence tells a running `kiosk run` to stop after the client ends (Windows).
fn stop_marker() -> PathBuf {
    crate::config::path().with_file_name("kiosk.stop")
}

/// How a system tool is run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// On this terminal, waited for.
    Status,
    /// Its output captured, waited for.
    Output,
    /// Started and left running.
    Spawn,
}

/// What a finished tool left: its exit code (`None`: ended by a signal, or
/// not waited for) and what it printed (with [`How::Output`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ran {
    pub code: Option<i32>,
    pub stdout: String,
}

impl Ran {
    fn success(&self) -> bool {
        self.code == Some(0)
    }
}

/// Runs the system's own tools (`launchctl`, `reg`, the launcher, the client).
pub trait Runner {
    fn run(&self, how: How, program: &Path, args: &[String]) -> std::io::Result<Ran>;
}

/// The real thing.
struct System;

impl Runner for System {
    fn run(&self, how: How, program: &Path, args: &[String]) -> std::io::Result<Ran> {
        let mut c = Command::new(program);
        c.args(args);
        match how {
            How::Status => Ok(Ran { code: c.status()?.code(), stdout: String::new() }),
            How::Output => {
                let o = c.output()?;
                Ok(Ran { code: o.status.code(), stdout: String::from_utf8_lossy(&o.stdout).into_owned() })
            }
            How::Spawn => c.spawn().map(|_| Ran::default()),
        }
    }
}

/// The systems with their own way of keeping the client running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Os {
    Linux,
    Mac,
    Windows,
    Other,
}

impl Os {
    fn current() -> Self {
        if cfg!(target_os = "linux") {
            Os::Linux
        } else if cfg!(target_os = "macos") {
            Os::Mac
        } else if cfg!(windows) {
            Os::Windows
        } else {
            Os::Other
        }
    }
}

/// Everything `kiosk` acts on, so each system's way is tested on every system.
struct Kiosk<'a> {
    os: Os,
    exe: PathBuf,
    home: Option<PathBuf>,
    /// The Linux launcher, if installed.
    launcher: Option<PathBuf>,
    /// `kiosk.stop` (Windows).
    marker: PathBuf,
    sys: &'a dyn Runner,
    /// Wait between the client ending and its next start.
    pause: Duration,
}

fn args<const N: usize>(a: [&str; N]) -> Vec<String> {
    a.map(String::from).to_vec()
}

impl Kiosk<'_> {
    fn ok(&self, program: &str, args: Vec<String>) -> bool {
        self.sys.run(How::Output, Path::new(program), &args).is_ok_and(|r| r.success())
    }

    fn quiet(&self, program: &str, args: Vec<String>) {
        let _ = self.sys.run(How::Output, Path::new(program), &args);
    }

    fn mac_uid(&self) -> String {
        self.sys.run(How::Output, Path::new("id"), &args(["-u"])).map(|r| r.stdout.trim().to_string()).unwrap_or_default()
    }

    /// Do `action`. `Ok(Some(code))`: the program ends with this exit code (Linux hands over to its launcher).
    fn act(&self, action: &str, server: Option<&str>) -> anyhow::Result<Option<i32>> {
        let exe = &self.exe;
        match self.os {
            Os::Linux => {
                let Some(launcher) = &self.launcher else {
                    bail!(
                        "tapkvm-client-kiosk is not installed: install the tapkvm-client package, or use scripts/deploy-client.sh --kiosk"
                    );
                };
                let mut a: Vec<String> = vec![];
                if action != "run" {
                    a.push(action.into());
                }
                a.extend(server.map(String::from));
                let st = self.sys.run(How::Status, launcher, &a).context("cannot start tapkvm-client-kiosk")?;
                Ok(Some(st.code.unwrap_or(1)))
            }
            Os::Mac => {
                let plist = mac_plist_path(self.home.as_deref().context("HOME is not set")?);
                let domain = format!("gui/{}", self.mac_uid());
                let target = format!("{domain}/{MAC_LABEL}");
                let path = plist.display().to_string();
                match action {
                    "enable" => {
                        std::fs::create_dir_all(plist.parent().unwrap())?;
                        // Loaded already (an earlier enable): unload first, so the new file is the one used.
                        self.quiet("launchctl", vec!["bootout".into(), target.clone()]);
                        std::fs::write(&plist, mac_plist(exe, server)).with_context(|| format!("cannot write {}", plist.display()))?;
                        if !self.ok("launchctl", vec!["bootstrap".into(), domain.clone(), path.clone()])
                            && !self.ok("launchctl", vec!["load".into(), "-w".into(), path.clone()])
                        {
                            bail!(
                                "launchctl could not load {} (run this in the desktop session of the user who is logged in)",
                                plist.display()
                            );
                        }
                        println!("kiosk: on. The client plays full screen now and each time you log in. If it stops, it starts again.");
                        Ok(None)
                    }
                    "disable" => {
                        if !self.ok("launchctl", vec!["bootout".into(), target.clone()]) {
                            self.quiet("launchctl", vec!["unload".into(), "-w".into(), path.clone()]);
                        }
                        let _ = std::fs::remove_file(&plist);
                        println!("kiosk: off");
                        Ok(None)
                    }
                    "status" => {
                        println!("{}", self.mac_status(&plist, &target));
                        Ok(None)
                    }
                    // launchd runs `--fullscreen` itself; this is the same thing by hand.
                    _ => self.supervise(server).map(|()| None),
                }
            }
            Os::Windows => match action {
                "enable" => {
                    let _ = std::fs::remove_file(&self.marker);
                    let value = win_run_value(exe, server);
                    if !self.ok("reg", win_reg_args(Some(&value))) {
                        bail!("could not add the start entry for this user (reg add {WIN_RUN_KEY})");
                    }
                    let mut a = args(["kiosk", "run"]);
                    a.extend(server.map(String::from));
                    self.sys.run(How::Spawn, exe, &a).context("the start entry is saved, but the client could not be started now")?;
                    println!("kiosk: on. The client plays full screen now and each time you sign in. If it stops, it starts again.");
                    Ok(None)
                }
                "disable" => {
                    self.quiet("reg", win_reg_args(None));
                    if let Some(d) = self.marker.parent() {
                        let _ = std::fs::create_dir_all(d);
                    }
                    std::fs::write(&self.marker, b"stop")?;
                    println!("kiosk: off. A client that is playing now stays until you close it.");
                    Ok(None)
                }
                "status" => {
                    let on = self.ok("reg", args(["query", WIN_RUN_KEY, "/v", WIN_RUN_NAME]));
                    println!("{}", if on { "on" } else { "off" });
                    Ok(None)
                }
                _ => self.supervise(server).map(|()| None),
            },
            Os::Other => bail!("kiosk is not available on this system"),
        }
    }

    /// macOS: what `kiosk status` says.
    fn mac_status(&self, plist: &Path, target: &str) -> &'static str {
        let on = plist.is_file();
        let running = on && self.ok("launchctl", vec!["print".into(), target.into()]);
        if !on {
            "off"
        } else if running {
            "on, loaded"
        } else {
            "on, starts at the next login"
        }
    }

    /// Start `--fullscreen` again whenever it fails, until it quits cleanly
    /// (Quit in the client, D133) or `disable` leaves its marker.
    fn supervise(&self, server: Option<&str>) -> anyhow::Result<()> {
        let _ = std::fs::remove_file(&self.marker);
        loop {
            let mut a = args(["--fullscreen"]);
            a.extend(server.map(String::from));
            let st = self.sys.run(How::Status, &self.exe, &a).context("cannot start the client")?;
            if self.marker.is_file() {
                let _ = std::fs::remove_file(&self.marker);
                return Ok(());
            }
            if st.success() {
                return Ok(()); // Quit: until the next sign-in
            }
            let how = st.code.map_or("ended by a signal".to_string(), |c| format!("exit status: {c}"));
            tracing::warn!("the client ended ({how}). Starting it again in {} s", self.pause.as_secs());
            std::thread::sleep(self.pause);
        }
    }
}

/// Preferences → Full screen at login (D144: from the window, not a command):
/// on for `server` (the default server, or the only one), or off.
pub fn set_at_login(on: bool, server: Option<&str>) -> anyhow::Result<()> {
    if let Some(s) = server
        && !valid_server(s)
    {
        bail!("'{s}' is not a server name or address");
    }
    let os = Os::current();
    let k = Kiosk {
        os,
        exe: crate::update::program_path().context("cannot tell where this program is")?,
        home: std::env::var_os("HOME").map(PathBuf::from),
        launcher: if os == Os::Linux { linux_launcher() } else { None },
        marker: stop_marker(),
        sys: &System,
        pause: Duration::from_secs(RESTART_SECS),
    };
    match k.act(if on { "enable" } else { "disable" }, server)? {
        None | Some(0) => Ok(()),
        Some(c) => bail!("the full-screen launcher ended with exit status {c}"),
    }
}

pub fn run(action: &str, server: Option<&str>) -> anyhow::Result<()> {
    if let Some(s) = server
        && !valid_server(s)
    {
        bail!("'{s}' is not a server name or address");
    }
    let exe = crate::update::program_path().context("cannot tell where this program is")?;
    match action {
        "enable" | "disable" | "status" | "run" => {}
        _ => bail!("kiosk: enable, disable, status or run (see --help)"),
    }
    let os = Os::current();
    let k = Kiosk {
        os,
        exe,
        home: std::env::var_os("HOME").map(PathBuf::from),
        launcher: if os == Os::Linux { linux_launcher() } else { None },
        marker: stop_marker(),
        sys: &System,
        pause: Duration::from_secs(RESTART_SECS),
    };
    if let Some(code) = k.act(action, server)? {
        std::process::exit(code);
    }
    Ok(())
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
            "<string>/Applications/TapKVM.app/Contents/MacOS/tapkvm-client</string>\n        <string>--fullscreen</string>\n        <string>box.local</string>",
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

    /// D144: Preferences → Full screen at login refuses a name that is not an
    /// address or a saved name before anything is changed.
    #[test]
    fn full_screen_at_login_takes_only_a_server_name() {
        assert!(set_at_login(true, Some("a;b")).unwrap_err().to_string().contains("not a server name"));
    }

    #[test]
    fn unknown_actions_and_bad_names_are_refused_before_anything_is_changed() {
        assert!(run("install", None).unwrap_err().to_string().contains("enable, disable, status or run"));
        assert!(run("enable", Some("a;b")).unwrap_err().to_string().contains("not a server name"));
    }

    /// Records what would be run; answers from a list (then: success).
    #[derive(Default)]
    struct Fake {
        calls: std::cell::RefCell<Vec<String>>,
        answers: std::cell::RefCell<std::collections::VecDeque<std::io::Result<Ran>>>,
        /// Leave the stop marker here when the client is started (`disable` meanwhile).
        stop_at: Option<PathBuf>,
    }

    impl Runner for Fake {
        fn run(&self, how: How, program: &Path, args: &[String]) -> std::io::Result<Ran> {
            self.calls.borrow_mut().push(format!("{how:?} {} {}", program.display(), args.join(" ")).trim_end().to_string());
            if let Some(m) = &self.stop_at {
                std::fs::write(m, b"stop").unwrap();
            }
            self.answers.borrow_mut().pop_front().unwrap_or(Ok(Ran { code: Some(0), stdout: String::new() }))
        }
    }

    fn code(c: i32) -> std::io::Result<Ran> {
        Ok(Ran { code: Some(c), stdout: String::new() })
    }

    fn fake(answers: Vec<std::io::Result<Ran>>) -> Fake {
        Fake { answers: std::cell::RefCell::new(answers.into()), ..Default::default() }
    }

    fn kiosk<'a>(os: Os, dir: &Path, sys: &'a Fake) -> Kiosk<'a> {
        Kiosk {
            os,
            exe: PathBuf::from("/opt/tapkvm/tapkvm-client"),
            home: Some(dir.to_path_buf()),
            launcher: None,
            marker: dir.join("kiosk.stop"),
            sys,
            pause: Duration::ZERO,
        }
    }

    fn calls(f: &Fake) -> Vec<String> {
        f.calls.borrow().clone()
    }

    fn tmp(name: &str) -> PathBuf {
        crate::fake_server::tmp(&format!("kiosk-{name}"))
    }

    #[test]
    fn linux_hands_over_to_the_launcher_and_ends_with_its_exit_code() {
        let dir = tmp("linux");
        let f = fake(vec![code(0), code(3), Ok(Ran::default()), Err(std::io::ErrorKind::NotFound.into())]);
        let mut k = kiosk(Os::Linux, &dir, &f);
        assert!(k.act("enable", None).unwrap_err().to_string().contains("tapkvm-client-kiosk is not installed"));
        k.launcher = Some("/usr/bin/tapkvm-client-kiosk".into());
        assert_eq!(k.act("enable", Some("box.local")).unwrap(), Some(0));
        assert_eq!(k.act("run", None).unwrap(), Some(3), "`run` is the launcher without an action");
        assert_eq!(k.act("status", None).unwrap(), Some(1), "ended by a signal");
        assert!(k.act("disable", None).unwrap_err().to_string().contains("cannot start tapkvm-client-kiosk"));
        assert_eq!(
            calls(&f),
            [
                "Status /usr/bin/tapkvm-client-kiosk enable box.local",
                "Status /usr/bin/tapkvm-client-kiosk",
                "Status /usr/bin/tapkvm-client-kiosk status",
                "Status /usr/bin/tapkvm-client-kiosk disable"
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mac_enable_writes_the_agent_and_loads_it_the_new_way_or_the_old() {
        let dir = tmp("mac");
        let uid = || Ok(Ran { code: Some(0), stdout: "501\n".into() });
        let f = fake(vec![uid(), code(3), code(0)]);
        let k = kiosk(Os::Mac, &dir, &f);
        k.act("enable", Some("box.local")).unwrap();
        let plist = mac_plist_path(&dir);
        assert_eq!(std::fs::read_to_string(&plist).unwrap(), mac_plist(&k.exe, Some("box.local")));
        let p = plist.display();
        assert_eq!(
            calls(&f),
            [
                "Output id -u".to_string(),
                "Output launchctl bootout gui/501/org.tapkvm.viewer-kiosk".into(),
                format!("Output launchctl bootstrap gui/501 {p}"),
            ],
            "unloaded first, so the new file is the one used"
        );
        // An older launchctl: `load -w`; neither works: said so.
        let f = fake(vec![uid(), code(0), code(5), code(0)]);
        kiosk(Os::Mac, &dir, &f).act("enable", None).unwrap();
        assert_eq!(calls(&f).last().unwrap(), &format!("Output launchctl load -w {p}"));
        let f = fake(vec![uid(), code(0), code(5), code(5)]);
        let e = kiosk(Os::Mac, &dir, &f).act("enable", None).unwrap_err();
        assert!(e.to_string().contains("launchctl could not load"), "{e}");
        // No home folder: nothing done.
        let f = fake(vec![]);
        let mut k = kiosk(Os::Mac, &dir, &f);
        k.home = None;
        assert!(k.act("enable", None).unwrap_err().to_string().contains("HOME is not set"));
        assert!(calls(&f).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn mac_disable_and_status() {
        let dir = tmp("mac-off");
        let plist = mac_plist_path(&dir);
        let f = fake(vec![]);
        let k = kiosk(Os::Mac, &dir, &f);
        assert_eq!(k.mac_status(&plist, "gui/501/x"), "off");
        std::fs::create_dir_all(plist.parent().unwrap()).unwrap();
        std::fs::write(&plist, "x").unwrap();
        assert_eq!(k.mac_status(&plist, "gui/501/x"), "on, loaded");
        let f = fake(vec![code(113)]);
        assert_eq!(kiosk(Os::Mac, &dir, &f).mac_status(&plist, "gui/501/x"), "on, starts at the next login");
        k.act("status", None).unwrap();
        // Disable: `bootout`, else the older `unload -w`; the file goes either way.
        let f = fake(vec![Ok(Ran { code: Some(0), stdout: "501".into() }), code(3), code(0)]);
        kiosk(Os::Mac, &dir, &f).act("disable", None).unwrap();
        assert!(!plist.exists());
        assert_eq!(calls(&f).last().unwrap(), &format!("Output launchctl unload -w {}", plist.display()));
        let f = fake(vec![]);
        kiosk(Os::Mac, &dir, &f).act("disable", None).unwrap();
        assert_eq!(calls(&f).len(), 2, "bootout worked: no unload");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn windows_adds_a_start_entry_starts_the_supervisor_and_leaves_a_stop_marker() {
        let dir = tmp("win");
        std::fs::write(dir.join("kiosk.stop"), b"stop").unwrap();
        let f = fake(vec![]);
        let k = kiosk(Os::Windows, &dir, &f);
        k.act("enable", Some("10.0.0.5")).unwrap();
        assert!(!dir.join("kiosk.stop").exists(), "an old stop marker is cleared");
        let value = win_run_value(&k.exe, Some("10.0.0.5"));
        assert_eq!(
            calls(&f),
            [format!("Output reg {}", win_reg_args(Some(&value)).join(" ")), "Spawn /opt/tapkvm/tapkvm-client kiosk run 10.0.0.5".into()]
        );
        let f = fake(vec![code(1)]);
        assert!(kiosk(Os::Windows, &dir, &f).act("enable", None).unwrap_err().to_string().contains("could not add the start entry"));
        let f = fake(vec![code(0), Err(std::io::ErrorKind::PermissionDenied.into())]);
        assert!(kiosk(Os::Windows, &dir, &f).act("enable", None).unwrap_err().to_string().contains("could not be started now"));
        // Disable: the entry removed, and a playing client told not to start again.
        let f = fake(vec![]);
        let mut k = kiosk(Os::Windows, &dir, &f);
        k.marker = dir.join("sub/kiosk.stop");
        k.act("disable", None).unwrap();
        assert_eq!(calls(&f), [format!("Output reg {}", win_reg_args(None).join(" "))]);
        assert!(k.marker.is_file());
        for answer in [0, 1] {
            let f = fake(vec![code(answer)]);
            kiosk(Os::Windows, &dir, &f).act("status", None).unwrap();
            assert_eq!(calls(&f), [format!("Output reg query {WIN_RUN_KEY} /v {WIN_RUN_NAME}")]);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_supervisor_starts_the_client_again_until_it_quits_or_is_told_to_stop() {
        let dir = tmp("supervise");
        // Fails twice (one of them killed), then Quit.
        let f = fake(vec![code(1), Ok(Ran::default()), code(0)]);
        kiosk(Os::Windows, &dir, &f).act("run", Some("box")).unwrap();
        assert_eq!(calls(&f), vec!["Status /opt/tapkvm/tapkvm-client --fullscreen box"; 3]);
        // `disable` meanwhile: no new start even though the client failed.
        let f = Fake { stop_at: Some(dir.join("kiosk.stop")), ..fake(vec![code(1)]) };
        kiosk(Os::Mac, &dir, &f).act("run", None).unwrap();
        assert_eq!(calls(&f).len(), 2, "id -u, then one start");
        assert!(!dir.join("kiosk.stop").exists(), "the marker is used up");
        let f = fake(vec![Err(std::io::ErrorKind::NotFound.into())]);
        assert!(kiosk(Os::Windows, &dir, &f).act("run", None).unwrap_err().to_string().contains("cannot start the client"));
        let f = fake(vec![]);
        assert!(kiosk(Os::Other, &dir, &f).act("enable", None).unwrap_err().to_string().contains("not available on this system"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_real_runner_reports_exit_codes_and_output() {
        #[cfg(unix)]
        {
            let r = System.run(How::Output, Path::new("sh"), &args(["-c", "echo hi; exit 3"])).unwrap();
            assert_eq!(r, Ran { code: Some(3), stdout: "hi\n".into() });
            assert_eq!(System.run(How::Status, Path::new("true"), &[]).unwrap().code, Some(0));
            assert_eq!(System.run(How::Spawn, Path::new("true"), &[]).unwrap(), Ran::default());
        }
        assert!(System.run(How::Output, Path::new("/nonexistent/tool"), &[]).is_err());
        assert_eq!(Os::current() == Os::Linux, cfg!(target_os = "linux"));
    }
}
