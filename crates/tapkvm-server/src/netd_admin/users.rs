//! Linux accounts: list, create, passwords, sudo rights.
//!
//! Part of the root helper's admin operations (`netd_admin/mod.rs` has the shared helpers).

use super::*;

// ===================================================================== users

#[derive(Debug, Clone)]
pub struct Passwd {
    pub name: String,
    pub uid: u32,
    pub gid: u32,
    pub home: String,
    pub shell: String,
}

pub fn parse_passwd(text: &str) -> Vec<Passwd> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            (f.len() >= 7).then(|| Passwd {
                name: f[0].into(),
                uid: f[2].parse().unwrap_or(u32::MAX),
                gid: f[3].parse().unwrap_or(u32::MAX),
                home: f[5].into(),
                shell: f[6].into(),
            })
        })
        .collect()
}

pub fn passwd() -> Vec<Passwd> {
    parse_passwd(&std::fs::read_to_string("/etc/passwd").unwrap_or_default())
}

pub fn is_login_user(p: &Passwd) -> bool {
    p.uid == 0 || ((1000..65534).contains(&p.uid) && !p.shell.ends_with("nologin") && !p.shell.ends_with("false"))
}

pub fn user(name: &str) -> anyhow::Result<Passwd> {
    find(&passwd(), name)
}

pub fn group_members(group: &str) -> Vec<String> {
    std::fs::read_to_string("/etc/group")
        .unwrap_or_default()
        .lines()
        .find(|l| l.starts_with(&format!("{group}:")))
        .and_then(|l| l.split(':').nth(3))
        .map(|m| m.split(',').filter(|s| !s.is_empty()).map(String::from).collect())
        .unwrap_or_default()
}

pub fn valid_linux_name(n: &str) -> bool {
    let mut c = n.chars();
    matches!(c.next(), Some('a'..='z' | '_'))
        && n.len() <= 32
        && c.all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_' || ch == '-')
}

pub(crate) fn valid_unix_password(p: &str) -> anyhow::Result<()> {
    anyhow::ensure!(p.len() >= 8 && p.len() <= 256, "password must be 8–256 characters");
    anyhow::ensure!(!p.contains(['\n', '\r', ':']), "password must not contain ':' or line breaks");
    Ok(())
}

pub async fn linux_users() -> Res {
    let group = group_members(crate::netd_compliance::sudo_group());
    let nopw = crate::netd_compliance::nopasswd_users();
    let mut users: Vec<Value> = vec![];
    for p in passwd().iter().filter(|p| is_login_user(p)) {
        let keys = read_keys(p).map(|k| k.len()).unwrap_or(0);
        // What sudo itself says (PORT-3); the group only if sudo can't answer.
        let sudo = p.uid == 0 || crate::netd_compliance::sudo_allowed(&p.name).await.unwrap_or_else(|| group.contains(&p.name));
        users.push(
            json!({ "name": p.name, "uid": p.uid, "home": p.home, "shell": p.shell, "sudo": sudo, "nopasswd": nopw.contains(&p.name), "keys": keys }),
        );
    }
    Ok(json!({ "users": users, "sshd": sshd_effective().await.unwrap_or(Value::Null) }))
}

/// The login shell for a new account: zsh when the installer set it up (D88,
/// with Oh My Zsh through /etc/skel/.zshrc), else bash.
fn login_shell() -> &'static str {
    ["/usr/bin/zsh", "/bin/zsh"].into_iter().find(|p| std::path::Path::new(p).exists()).unwrap_or("/bin/bash")
}

pub async fn create_linux_user(name: &str, password: Option<&str>, sudo: bool) -> Res {
    create_linux_user_in(&passwd(), name, password, sudo).await
}

/// The account `name` in `accounts` (the system's: [`passwd`]).
pub(super) fn find(accounts: &[Passwd], name: &str) -> anyhow::Result<Passwd> {
    accounts.iter().find(|p| p.name == name).cloned().ok_or_else(|| anyhow::anyhow!("no such user '{name}'"))
}

/// [`create_linux_user`] next to the existing `accounts`.
pub(crate) async fn create_linux_user_in(accounts: &[Passwd], name: &str, password: Option<&str>, sudo: bool) -> Res {
    anyhow::ensure!(valid_linux_name(name), "invalid name (use lowercase letters, digits, _ and -, and start with a letter)");
    anyhow::ensure!(find(accounts, name).is_err(), "user '{name}' already exists");
    if let Some(p) = password {
        valid_unix_password(p)?;
    }
    // Check before anything is created: never a half-made account.
    if sudo {
        crate::netd_compliance::ensure_sudo_installed()?;
    }
    run("useradd", &["-m", "-s", login_shell(), name], 30).await?;
    if sudo {
        crate::netd_compliance::grant_sudo(name).await?;
    }
    if let Some(p) = password {
        run_stdin("chpasswd", &[], &format!("{name}:{p}\n")).await?;
    }
    Ok(json!({ "name": name }))
}

pub async fn delete_linux_user(name: &str, remove_home: bool) -> Res {
    delete_linux_user_in(&passwd(), passwd, name, remove_home).await
}

/// [`delete_linux_user`] from `accounts`; `again` reads them after an error of userdel.
pub(crate) async fn delete_linux_user_in(accounts: &[Passwd], again: impl FnOnce() -> Vec<Passwd>, name: &str, remove_home: bool) -> Res {
    let u = find(accounts, name)?;
    anyhow::ensure!(u.uid >= 1000, "refusing to delete system account '{name}'");
    anyhow::ensure!(name != crate::config::SERVICE_USER && name != "tapkvm", "refusing to delete the service account");
    if read_keys(&u).is_ok_and(|k| !k.is_empty()) {
        keep_a_way_in(accounts, &u).await?;
    }
    let mut args = vec![];
    if remove_home {
        args.push("-r");
    }
    args.push(name);
    let done = run("userdel", &args, 60).await;
    let mut warning = None;
    if let Err(e) = done {
        // userdel also ends with an error when only the home folder or the mail
        // stayed. The account is gone then. An empty list was not read.
        let now = again();
        if now.is_empty() || find(&now, name).is_ok() {
            return Err(e);
        }
        let stays = if remove_home && Path::new(&u.home).exists() { format!(". The home folder {} stays", u.home) } else { String::new() };
        warning = Some(format!("The account is deleted, but there was a problem: {e}{stays}"));
        tracing::warn!("Linux account {name}: {}", warning.as_deref().unwrap_or_default());
    }
    crate::netd_compliance::remove_own_sudoers(name);
    Ok(json!({ "warning": warning }))
}

pub async fn set_linux_password(name: &str, password: &str) -> Res {
    set_linux_password_in(&passwd(), name, password).await
}

pub(crate) async fn set_linux_password_in(accounts: &[Passwd], name: &str, password: &str) -> Res {
    find(accounts, name)?;
    valid_unix_password(password)?;
    run_stdin("chpasswd", &[], &format!("{name}:{password}\n")).await?;
    Ok(json!({}))
}

/// Account changes against a list of accounts of the test's own; useradd,
/// userdel and chpasswd are scripted (D142), so nothing on this machine changes.
#[cfg(test)]
mod change_tests {
    use super::*;
    use crate::netd::nm::script::Script;

    fn accounts() -> Vec<Passwd> {
        parse_passwd(
            "root:x:0:0:root:/root:/bin/bash\ndaemon:x:1:1::/usr/sbin:/usr/sbin/nologin\nbob-test:x:1001:1001::/home/bob-test:/bin/bash\ntapkvm:x:1002:1002::/var/lib/tapkvm:/usr/sbin/nologin\n",
        )
    }

    async fn with<F: std::future::Future>(s: &std::sync::Arc<Script>, f: F) -> F::Output {
        crate::netd::nm::with_runner(s.clone(), f).await
    }

    #[tokio::test]
    async fn an_account_is_created_with_the_login_shell_and_an_optional_password() {
        let a = accounts();
        let s = Script::new(&[("useradd", Ok("")), ("chpasswd", Ok(""))]);
        assert!(with(&s, create_linux_user_in(&a, "Bad Name", None, false)).await.unwrap_err().to_string().contains("invalid name"));
        assert!(with(&s, create_linux_user_in(&a, "bob-test", None, false)).await.unwrap_err().to_string().contains("already exists"));
        assert!(with(&s, create_linux_user_in(&a, "carol", Some("short"), false)).await.unwrap_err().to_string().contains("8–256"));
        assert!(with(&s, create_linux_user_in(&a, "carol", Some("pass:word1"), false)).await.unwrap_err().to_string().contains("':'"));
        assert!(s.calls().is_empty(), "refused before anything runs");
        let v = with(&s, create_linux_user_in(&a, "carol", Some("a good password"), false)).await.unwrap();
        assert_eq!(v["name"], "carol");
        assert_eq!(s.calls(), [format!("useradd -m -s {} carol", login_shell()), "chpasswd ".to_string()]);
        assert!(s.calls().iter().all(|c| !c.contains("a good password")), "the password goes on stdin");
        s.clear();
        with(&s, create_linux_user_in(&a, "dave", None, false)).await.unwrap();
        assert_eq!(s.count("chpasswd"), 0, "no password: none set");
        s.set("useradd", Err("useradd: cannot lock /etc/passwd"));
        assert!(with(&s, create_linux_user_in(&a, "erin", None, false)).await.unwrap_err().to_string().contains("cannot lock"));
    }

    #[tokio::test]
    async fn only_ordinary_accounts_are_deleted() {
        let a = accounts();
        let s = Script::new(&[("userdel", Ok(""))]);
        assert!(
            with(&s, delete_linux_user_in(&a, || a.to_vec(), "nobody-here", true)).await.unwrap_err().to_string().contains("no such user")
        );
        assert!(
            with(&s, delete_linux_user_in(&a, || a.to_vec(), "daemon", true)).await.unwrap_err().to_string().contains("system account")
        );
        assert!(
            with(&s, delete_linux_user_in(&a, || a.to_vec(), "tapkvm", true)).await.unwrap_err().to_string().contains("service account")
        );
        assert!(s.calls().is_empty());
        with(&s, delete_linux_user_in(&a, || a.to_vec(), "bob-test", true)).await.unwrap();
        with(&s, delete_linux_user_in(&a, || a.to_vec(), "bob-test", false)).await.unwrap();
        assert_eq!(s.calls(), ["userdel -r bob-test", "userdel bob-test"]);
        s.set("userdel", Err("user bob-test is currently used by process 42"));
        assert!(with(&s, delete_linux_user_in(&a, || a.to_vec(), "bob-test", false)).await.is_err());
    }

    /// `userdel -r` deletes the account, but not a home folder of another owner,
    /// and ends with an error. The account is gone, so the delete is done.
    #[tokio::test]
    async fn an_error_of_userdel_after_the_account_is_gone_is_a_warning() {
        let home = crate::testtmp::dir("userdel-home");
        std::fs::create_dir_all(&home).unwrap();
        let mut a = accounts();
        a[2].home = home.to_string_lossy().into_owned();
        let without: Vec<Passwd> = a.iter().filter(|p| p.name != "bob-test").cloned().collect();
        let e = "userdel failed: userdel: /home/bob-test not owned by bob-test, not removing";
        let s = Script::new(&[("sshd -T", Ok("passwordauthentication yes\n")), ("userdel", Err(e))]);
        let v = with(&s, delete_linux_user_in(&a, || without.clone(), "bob-test", true)).await.unwrap();
        let w = v["warning"].as_str().unwrap();
        assert!(w.contains("not owned by bob-test") && w.contains(&format!("{} stays", home.display())), "{w}");
        // Still there, or no list of accounts to read: the delete failed.
        for now in [a.clone(), vec![]] {
            assert!(with(&s, delete_linux_user_in(&a, || now, "bob-test", true)).await.unwrap_err().to_string().contains("not owned"));
        }
        // No error, no warning.
        s.set("userdel", Ok(""));
        assert!(with(&s, delete_linux_user_in(&a, || without, "bob-test", true)).await.unwrap()["warning"].is_null());
    }

    #[tokio::test]
    async fn a_password_is_set_through_chpasswd() {
        let good = format!("good password {}", hex::encode(rand::random::<[u8; 6]>()));
        let a = accounts();
        let s = Script::new(&[("chpasswd", Ok(""))]);
        assert!(with(&s, set_linux_password_in(&a, "nobody-here", &good)).await.is_err());
        assert!(
            with(&s, set_linux_password_in(&a, "bob-test", &format!("line\nbreak{}", hex::encode(rand::random::<[u8; 4]>()))))
                .await
                .is_err()
        );
        with(&s, set_linux_password_in(&a, "bob-test", &good)).await.unwrap();
        assert_eq!(s.calls(), ["chpasswd "]);
        s.set("chpasswd", Err("PAM: Authentication token manipulation error"));
        assert!(with(&s, set_linux_password_in(&a, "bob-test", &good)).await.is_err());
    }

    #[tokio::test]
    async fn the_account_list_has_this_systems_login_users_and_sshd() {
        let s = Script::new(&[("sshd -T", Ok("port 22\npasswordauthentication yes\npermitrootlogin no\n"))]);
        let v = with(&s, linux_users()).await.unwrap();
        let users = v["users"].as_array().unwrap();
        assert!(users.iter().any(|u| u["name"] == "root" && u["sudo"] == true), "{v}");
        assert!(users.iter().all(|u| u["uid"] == 0 || u["uid"].as_u64().unwrap() >= 1000));
        assert_eq!(v["sshd"]["port"], "22");
        let s = Script::new(&[]);
        assert!(with(&s, linux_users()).await.unwrap()["sshd"].is_null(), "sshd not answering");
        assert!(group_members("no-such-group-x").is_empty());
    }
}
