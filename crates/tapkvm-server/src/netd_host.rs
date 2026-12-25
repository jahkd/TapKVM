//! The machine as the root helper's checks and fixes see it: system files
//! under `/` and the programs they run (D142).
//!
//! One seam, like `netd::nm::CommandRunner`: tests put a temporary root, a
//! scripted runner and a package manager in place with [`with`], so the
//! logic behaves the same on any host and never touches the real system.
//! Outside such a scope every call goes straight to the real file or
//! program, exactly as before.

use crate::netd::nm::CommandRunner;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::process::Command;

/// What a test puts in place of the machine.
#[derive(Clone)]
pub struct Fake {
    /// Stands for `/`: `/etc/x` is `<root>/etc/x`.
    pub root: PathBuf,
    /// Answers every program. Standard input, where there is one, arrives
    /// as one last argument.
    pub runner: Arc<dyn CommandRunner>,
    /// The package manager this "system" has (`apt`, `dnf`, …, or "").
    pub pm: &'static str,
    /// The operating system's profile id (`debian`, `ubuntu`, …).
    pub os: &'static str,
}

tokio::task_local! {
    static FAKE: Fake;
}

fn fake() -> Option<Fake> {
    FAKE.try_with(Fake::clone).ok()
}

/// Run `f` against `fake` (and keep it for tasks started with [`spawn`]).
#[cfg(test)]
pub async fn with<F: std::future::Future>(fake: Fake, f: F) -> F::Output {
    FAKE.scope(fake, f).await
}

/// An absolute system path (`/etc/...`), under the test root when there is one.
pub fn path(p: &str) -> PathBuf {
    FAKE.try_with(|f| f.root.join(p.trim_start_matches('/'))).unwrap_or_else(|_| PathBuf::from(p))
}

/// `p` under the test root inside a test scope; `None` outside one (the
/// caller then picks the real path, which may come from its own setting).
pub fn fake_path(p: &str) -> Option<PathBuf> {
    FAKE.try_with(|f| f.root.join(p.trim_start_matches('/'))).ok()
}

/// [`path`] as text, for code that keeps paths as strings.
pub fn path_str(p: &str) -> String {
    path(p).to_string_lossy().into_owned()
}

/// This system's package manager (`crate::modules::package_manager`).
pub fn package_manager() -> &'static str {
    FAKE.try_with(|f| f.pm).unwrap_or_else(|_| crate::modules::package_manager())
}

/// This system's operating-system profile id ("" when unknown).
pub fn os_id() -> &'static str {
    FAKE.try_with(|f| f.os).unwrap_or_else(|_| crate::distro::current().map_or("", |o| o.id.as_str()))
}

/// Run a program; its standard output, or an error with what it printed
/// (`crate::netd_admin::run`).
pub async fn run(prog: &str, args: &[&str], timeout_s: u64) -> anyhow::Result<String> {
    match fake() {
        Some(f) => f.runner.run(prog, args, timeout_s).await,
        None => crate::netd_admin::run(prog, args, timeout_s).await,
    }
}

/// [`run`] with extra environment variables (`crate::netd_admin::run_env`).
pub async fn run_env(prog: &str, args: &[&str], env: &[(&str, &str)], timeout_s: u64) -> anyhow::Result<String> {
    match fake() {
        Some(f) => f.runner.run(prog, args, timeout_s).await,
        None => crate::netd_admin::run_env(prog, args, env, timeout_s).await,
    }
}

/// Bytes free for `p` (an absolute system path). In a test: the line of `p`
/// in the file `/.free` of its root (`path bytes`), else plenty.
pub fn free_space(p: &str) -> Option<u64> {
    let Some(f) = fake_path("/.free") else { return crate::storage_locations::space(p).0 };
    let t = std::fs::read_to_string(f).unwrap_or_default();
    let line = t.lines().find_map(|l| l.strip_prefix(p)?.strip_prefix(' '));
    Some(line.and_then(|n| n.trim().parse().ok()).unwrap_or(1 << 40))
}

/// Run a program to its end, however long it takes, with what it prints added
/// to the file `log`. It gets no input, and nothing here ever kills it. Did it
/// succeed, and what it printed.
pub async fn run_logged(prog: &str, args: &[&str], log: &std::path::Path) -> (bool, String) {
    use std::io::{Read, Seek, SeekFrom, Write};
    let Ok(mut f) = std::fs::OpenOptions::new().append(true).read(true).open(log) else {
        return (false, format!("{} cannot be written", log.display()));
    };
    if let Some(fk) = fake() {
        let o = Out::of(fk.runner.run(prog, args, 0).await);
        let text = format!("{}{}", o.stdout, o.stderr);
        let _ = f.write_all(text.as_bytes());
        return (o.ok, text);
    }
    let from = f.seek(SeekFrom::End(0)).unwrap_or(0);
    let (Ok(out), Ok(err)) = (f.try_clone(), f.try_clone()) else { return (false, "too many open files".into()) };
    let ok = match Command::new(prog).args(args).stdin(std::process::Stdio::null()).stdout(out).stderr(err).status().await {
        Ok(s) => s.success(),
        Err(e) => {
            let _ = writeln!(f, "{prog} could not be started: {e}");
            false
        }
    };
    let mut text = vec![];
    let _ = f.seek(SeekFrom::Start(from)).and_then(|_| f.read_to_end(&mut text));
    (ok, String::from_utf8_lossy(&text).into_owned())
}

/// How a program ended: did it succeed, and what it printed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Out {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

impl Out {
    fn of(r: anyhow::Result<String>) -> Out {
        match r {
            Ok(stdout) => Out { ok: true, stdout, stderr: String::new() },
            Err(e) => Out { ok: false, stdout: String::new(), stderr: e.to_string() },
        }
    }
}

/// Run a program and return how it ended, whatever its exit status. `None`:
/// it couldn't be started or didn't finish within `timeout_s` (no limit
/// when `None`).
pub async fn output(prog: &str, args: &[&str], timeout_s: Option<u64>) -> Option<Out> {
    if let Some(f) = fake() {
        return Some(Out::of(f.runner.run(prog, args, timeout_s.unwrap_or(0)).await));
    }
    let fut = Command::new(prog).args(args).kill_on_drop(true).output();
    let o = match timeout_s {
        Some(s) => tokio::time::timeout(Duration::from_secs(s), fut).await.ok()?.ok()?,
        None => fut.await.ok()?,
    };
    Some(Out {
        ok: o.status.success(),
        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
    })
}

/// [`output`] with a time limit: an error if it can't be started, or
/// "`prog` `args` timed out".
pub async fn output_timed(prog: &str, args: &[&str], limit: Duration) -> anyhow::Result<Out> {
    if let Some(f) = fake() {
        return Ok(Out::of(f.runner.run(prog, args, limit.as_secs()).await));
    }
    let fut = Command::new(prog).args(args).kill_on_drop(true).output();
    let o = tokio::time::timeout(limit, fut).await.map_err(|_| anyhow::anyhow!("{prog} {} timed out", args.join(" ")))??;
    Ok(Out {
        ok: o.status.success(),
        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
    })
}

/// [`output`] for code that is not async (it waits for the program).
/// `None`: it couldn't be started.
pub fn output_sync(prog: &str, args: &[&str]) -> Option<Out> {
    if let Some(f) = fake() {
        // The test runners answer at once; poll until they do.
        let mut fut = f.runner.run(prog, args, 0);
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        loop {
            if let std::task::Poll::Ready(r) = fut.as_mut().poll(&mut cx) {
                return Some(Out::of(r));
            }
            std::thread::yield_now();
        }
    }
    let o = std::process::Command::new(prog).args(args).output().ok()?;
    Some(Out {
        ok: o.status.success(),
        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
    })
}

/// Run a program with `input` on its standard input (no temp file, no
/// shell). An error if it can't be started or doesn't finish in time
/// ("`prog` timed out"); otherwise how it ended.
pub async fn run_input(prog: &str, args: &[&str], input: &str, timeout_s: u64) -> anyhow::Result<Out> {
    use tokio::io::AsyncWriteExt;
    if let Some(f) = fake() {
        let mut all: Vec<&str> = args.to_vec();
        all.push(input);
        return Ok(Out::of(f.runner.run(prog, &all, timeout_s).await));
    }
    let mut c = Command::new(prog)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let mut stdin = c.stdin.take().expect("piped");
    stdin.write_all(input.as_bytes()).await?;
    drop(stdin);
    let o = tokio::time::timeout(Duration::from_secs(timeout_s), c.wait_with_output())
        .await
        .map_err(|_| anyhow::anyhow!("{prog} timed out"))??;
    Ok(Out {
        ok: o.status.success(),
        stdout: String::from_utf8_lossy(&o.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&o.stderr).into_owned(),
    })
}

/// `tokio::spawn`, keeping a test's machine for the new task.
pub fn spawn<F>(f: F)
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    match fake() {
        Some(fk) => tokio::spawn(FAKE.scope(fk, f)),
        None => tokio::spawn(f),
    };
}

/// A scripted runner for [`Fake`]: answers by the first rule whose prefix
/// starts the command line (`prog arg1 arg2 …`) and records every line.
/// Run blocking work off the async threads (`tokio::task::spawn_blocking`),
/// on the same machine as the caller.
pub async fn spawn_blocking<T, F>(f: F) -> Result<T, tokio::task::JoinError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    let fk = fake();
    tokio::task::spawn_blocking(move || match fk {
        Some(fk) => FAKE.sync_scope(fk, f),
        None => f(),
    })
    .await
}

#[cfg(test)]
pub mod script {
    use super::*;
    use std::sync::Mutex;

    type Reply = Arc<dyn Fn(&[&str]) -> Result<String, String> + Send + Sync>;

    #[derive(Default)]
    pub struct Script {
        rules: Vec<(String, Reply)>,
        pub calls: Mutex<Vec<String>>,
    }

    impl Script {
        pub fn new() -> Script {
            Script::default()
        }
        /// Answer `prefix…` with `reply` (Ok = stdout, Err = failure text).
        pub fn on(self, prefix: &str, reply: Result<&str, &str>) -> Script {
            let r = reply.map(String::from).map_err(String::from);
            self.on_fn(prefix, move |_| r.clone())
        }
        /// Answer `prefix…` by calling `f` with the arguments.
        pub fn on_fn(mut self, prefix: &str, f: impl Fn(&[&str]) -> Result<String, String> + Send + Sync + 'static) -> Script {
            self.rules.push((prefix.to_string(), Arc::new(f)));
            self
        }
        pub fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
        /// Was a command starting with `prefix` run?
        pub fn ran(&self, prefix: &str) -> bool {
            self.calls().iter().any(|c| c.starts_with(prefix))
        }
    }

    impl CommandRunner for Script {
        fn run<'a>(&'a self, prog: &'a str, args: &'a [&'a str], _t: u64) -> futures_util::future::BoxFuture<'a, anyhow::Result<String>> {
            let line = format!("{prog} {}", args.join(" "));
            self.calls.lock().unwrap().push(line.clone());
            let r = self.rules.iter().find(|(k, _)| line.starts_with(k.as_str())).map(|(_, f)| f(args));
            Box::pin(async move {
                match r {
                    Some(Ok(s)) => Ok(s),
                    Some(Err(e)) => Err(anyhow::anyhow!("{e}")),
                    None => Err(anyhow::anyhow!("not scripted: {line}")),
                }
            })
        }
    }

    /// A fresh test root at `crate::testtmp::dir(name)`, a script, apt on Debian.
    pub fn machine(name: &str, s: Script) -> (Fake, Arc<Script>, PathBuf) {
        let root = crate::testtmp::dir(name);
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let s = Arc::new(s);
        (Fake { root: root.clone(), runner: s.clone(), pm: "apt", os: "debian" }, s, root)
    }

    /// Write `text` at the system path `p` under `root` (parents made).
    pub fn put(root: &std::path::Path, p: &str, text: &str) {
        let f = root.join(p.trim_start_matches('/'));
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, text).unwrap();
    }

    /// The text at the system path `p` under `root` ("" if missing).
    pub fn get(root: &std::path::Path, p: &str) -> String {
        std::fs::read_to_string(root.join(p.trim_start_matches('/'))).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::script::*;
    use super::*;

    #[tokio::test]
    async fn outside_a_test_scope_everything_is_real() {
        assert_eq!(path("/etc/x"), PathBuf::from("/etc/x"));
        assert_eq!(package_manager(), crate::modules::package_manager());
        let o = output("sh", &["-c", "echo out; echo err >&2; exit 3"], Some(10)).await.unwrap();
        assert_eq!(o, Out { ok: false, stdout: "out\n".into(), stderr: "err\n".into() });
        assert!(output("/nonexistent/program", &[], None).await.is_none());
        let o = run_input("sh", &["-c", "cat; exit 0"], "hello", 10).await.unwrap();
        assert!(o.ok && o.stdout == "hello");
        assert!(run_input("sh", &["-c", "sleep 5"], "", 1).await.unwrap_err().to_string().contains("timed out"));
        assert!(run("sh", &["-c", "exit 1"], 10).await.is_err());
        assert_eq!(run_env("sh", &["-c", "echo $X"], &[("X", "y")], 10).await.unwrap(), "y\n");
        assert!(fake_path("/etc").is_none());
        assert_eq!(output_sync("sh", &["-c", "echo hi"]).unwrap().stdout, "hi\n");
        assert!(!output_timed("sh", &["-c", "exit 2"], Duration::from_secs(5)).await.unwrap().ok);
        let e = output_timed("sleep", &["5"], Duration::from_millis(100)).await.unwrap_err().to_string();
        assert_eq!(e, "sleep 5 timed out");
    }

    #[tokio::test]
    async fn inside_a_scope_the_test_machine_answers() {
        let (fk, s, root) = machine("host-seam", Script::new().on("echo", Ok("hi")).on_fn("cat", |a| Ok(a.join("+"))));
        with(fk, async {
            assert_eq!(path("/etc/x"), root.join("etc/x"));
            assert_eq!(path_str("etc/y"), root.join("etc/y").to_string_lossy());
            assert_eq!((package_manager(), os_id()), ("apt", "debian"));
            assert_eq!(run("echo", &[], 1).await.unwrap(), "hi");
            assert_eq!(run_env("echo", &[], &[("A", "b")], 1).await.unwrap(), "hi");
            assert_eq!(run_input("cat", &["-"], "text", 1).await.unwrap().stdout, "-+text", "input is the last argument");
            assert_eq!(output("nope", &[], None).await.unwrap().stderr, "not scripted: nope ");
            assert_eq!(fake_path("/a").unwrap(), root.join("a"));
            assert!(output_sync("echo", &[]).unwrap().ok);
            assert_eq!(output_timed("echo", &[], Duration::from_secs(1)).await.unwrap().stdout, "hi");
            let (tx, rx) = tokio::sync::oneshot::channel();
            spawn(async move {
                let _ = tx.send(path("/run/x"));
            });
            assert_eq!(rx.await.unwrap(), root.join("run/x"), "spawned tasks keep the machine");
        })
        .await;
        assert!(s.ran("echo") && s.ran("cat - text"));
    }
}
