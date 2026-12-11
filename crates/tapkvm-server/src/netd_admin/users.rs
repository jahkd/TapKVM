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
    passwd().into_iter().find(|p| p.name == name).ok_or_else(|| anyhow::anyhow!("no such user '{name}'"))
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
    anyhow::ensure!(valid_linux_name(name), "invalid name (lowercase letters, digits, _ and -; start with a letter)");
    anyhow::ensure!(user(name).is_err(), "user '{name}' already exists");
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
    let u = user(name)?;
    anyhow::ensure!(u.uid >= 1000, "refusing to delete system account '{name}'");
    anyhow::ensure!(name != crate::config::SERVICE_USER && name != "tapkvm", "refusing to delete the service account");
    let mut args = vec![];
    if remove_home {
        args.push("-r");
    }
    args.push(name);
    run("userdel", &args, 60).await?;
    crate::netd_compliance::remove_own_sudoers(name);
    Ok(json!({}))
}

pub async fn set_linux_password(name: &str, password: &str) -> Res {
    user(name)?;
    valid_unix_password(password)?;
    run_stdin("chpasswd", &[], &format!("{name}:{password}\n")).await?;
    Ok(json!({}))
}
