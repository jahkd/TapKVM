//! Root-side facts and fixes for the compliance page (DECISIONS.md D53).
//!
//! Runs inside `tapkvm-server netd` (root). Gathers what the unprivileged server
//! can't see (sudoers, sshd's effective settings, automatic updates, the
//! firewall, Wi-Fi blocking, the Lynis report) and applies the few fixes the
//! admin page offers. Every fix here is narrow, validated and reversible:
//!
//! * passwordless sudo: only TapKVM's own file per user, or commenting out that
//!   user's `NOPASSWD` lines in `/etc/sudoers.d/*`: always checked with
//!   `visudo -c` before it takes effect, rolled back otherwise;
//! * automatic security updates: the Debian `unattended-upgrades` package;
//! * Lynis (CISOfy's open-source security auditor, GPL-3): installed from the
//!   OS repository, run with `--quick --cronjob`, report read from
//!   `/var/log/lynis-report.dat`.

use crate::netd_admin::{Passwd, Res, is_login_user, parse_passwd};
use crate::netd_tools::host::{self, run};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SUDOERS_D: &str = "/etc/sudoers.d";
const LYNIS_REPORT: &str = "/var/log/lynis-report.dat";
const LYNIS_RUNNING: &str = "/run/tapkvm-netd/lynis.running";
const AUTO_UPGRADES: &str = "/etc/apt/apt.conf.d/20auto-upgrades";

/// The group that grants sudo here: `sudo` (Debian, Ubuntu) or `wheel`
/// (Fedora, Enterprise Linux, Arch).
pub(crate) fn sudo_group() -> &'static str {
    let groups = std::fs::read_to_string(host::path("/etc/group")).unwrap_or_default();
    if groups.lines().any(|l| l.starts_with("sudo:")) { "sudo" } else { "wheel" }
}

/// TapKVM's one sudoers drop-in for `user` (D111): it holds either the rule
/// with a password or the passwordless one, never both.
///
/// Why one file named `zz-…`: sudo reads `/etc/sudoers.d/` in byte order and
/// the **last** matching rule wins. With two files (`tapkvm-sudo-<user>` and
/// `tapkvm-nopasswd-<user>`), "sudo" sorted after "nopasswd" and silently
/// took passwordless sudo away again, and it also overrode other tools'
/// rules such as Raspberry Pi Imager's `010_pi-nopasswd`. `zz-` sorts after
/// the usual names (`010_…`, `90-cloud-init-users`, `README`, `tapkvm-…`), so
/// what the page sets is what sudo does.
///
/// Group membership alone isn't enough everywhere: Arch ships the `%wheel`
/// line commented out, and a sudoers with `Defaults targetpw` asks for root's
/// password (PORT-3), so an account the page calls "sudo" gets this rule on every distribution.
fn own_sudoers_file(user: &str) -> PathBuf {
    host::path(SUDOERS_D).join(format!("zz-tapkvm-{user}"))
}

/// File names earlier builds used; removed whenever the account's rule is
/// written or the account is deleted, so a stale one can't override it.
fn old_sudoers_files(user: &str) -> [PathBuf; 2] {
    let d = host::path(SUDOERS_D);
    [d.join(format!("tapkvm-sudo-{user}")), d.join(format!("tapkvm-nopasswd-{user}"))]
}

/// The text of [`own_sudoers_file`]. `Defaults:<user> !targetpw, !rootpw`:
/// a global `Defaults targetpw` (or `rootpw`) would otherwise ask for root's
/// password (or, passwordless, still ask); per-user Defaults take precedence
/// over the global ones wherever the file sits.
pub(crate) fn sudoers_text(user: &str, nopasswd: bool) -> String {
    format!(
        "# Managed by TapKVM (System → Linux users & SSH): sudo for {user}, {}.\n\
         # Named zz-… so it is read last: in sudoers the last matching rule wins.\n\
         Defaults:{user} !targetpw, !rootpw\n\
         {user} ALL=(ALL:ALL) {}ALL\n",
        if nopasswd { "without a password" } else { "with their own password" },
        if nopasswd { "NOPASSWD: " } else { "" }
    )
}

/// Does TapKVM's drop-in for `user` currently grant passwordless sudo?
fn own_rule_is_nopasswd(user: &str) -> bool {
    std::fs::read_to_string(own_sudoers_file(user))
        .is_ok_and(|t| t.lines().any(|l| !l.trim_start().starts_with('#') && l.contains("NOPASSWD")))
}

/// Write TapKVM's rule for `user` (checked by `visudo` first), then remove the
/// file names earlier builds used.
async fn write_own_rule(user: &str, nopasswd: bool) -> anyhow::Result<()> {
    install_sudoers(&own_sudoers_file(user), &sudoers_text(user, nopasswd)).await?;
    for p in old_sudoers_files(user) {
        let _ = std::fs::remove_file(p);
    }
    Ok(())
}

/// Write a sudoers drop-in through a temporary file checked by `visudo`, so a
/// bad rule can never break sudo. Names have no `.` or `~` (sudo skips those).
pub(crate) async fn install_sudoers(path: &Path, text: &str) -> anyhow::Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    set_mode(&tmp, 0o440)?;
    if let Err(e) = run("visudo", &["-cf", tmp.to_str().unwrap_or_default()], 20).await {
        let _ = std::fs::remove_file(&tmp);
        anyhow::bail!("sudo rejected the rule: {e}");
    }
    std::fs::rename(&tmp, path)?;
    // D109: sudo reads it (confined on Fedora/EL).
    crate::selinux::relabel(&[path], false);
    Ok(())
}

/// Give `name` sudo: the distribution's admin group (other tools such as
/// polkit look at it) plus TapKVM's own rule (which is what makes sudo work).
/// An account that already has passwordless sudo through TapKVM keeps it.
pub(crate) async fn grant_sudo(name: &str) -> anyhow::Result<()> {
    ensure_sudo_installed()?;
    let g = sudo_group();
    if !group_members(g).iter().any(|m| m == name) {
        run("usermod", &["-aG", g, name], 30).await?;
    }
    write_own_rule(name, own_rule_is_nopasswd(name)).await
}

/// sudo rights need sudo itself (`visudo` checks every rule TapKVM writes).
pub(crate) fn ensure_sudo_installed() -> anyhow::Result<()> {
    let found = ["/usr/sbin/visudo", "/usr/bin/visudo", "/sbin/visudo", "/bin/visudo"].iter().any(|p| host::path(p).exists());
    anyhow::ensure!(found, "sudo is not installed on this system (install the sudo package, or run the installer again)");
    Ok(())
}

/// Remove TapKVM's sudo rules for an account (when it is deleted, so a later
/// account with the same name doesn't inherit them).
pub(crate) fn remove_own_sudoers(name: &str) {
    let _ = std::fs::remove_file(own_sudoers_file(name));
    for p in old_sudoers_files(name) {
        let _ = std::fs::remove_file(p);
    }
}

/// Does sudo let `name` run a command without a password **right now**? Asked
/// from sudo itself, as that user: `runuser -u NAME -- sudo -n -k true`
/// (`-n`: never prompt, `-k`: ignore any cached sign-in). This is the
/// effective result of every rule, file order and Defaults line, so the page
/// can't report a change sudo doesn't honour. `None` if sudo can't say (no
/// `runuser`, or `Defaults requiretty`).
pub(crate) async fn sudo_effective_nopasswd(name: &str) -> Option<bool> {
    let out = host::output("runuser", &["-u", name, "--", "sudo", "-n", "-k", "true"], Some(15)).await?;
    parse_sudo_probe(out.ok, &out.stderr)
}

/// The answer of [`sudo_effective_nopasswd`]'s probe.
pub(crate) fn parse_sudo_probe(ok: bool, stderr: &str) -> Option<bool> {
    if ok {
        return Some(true);
    }
    let e = stderr.to_ascii_lowercase();
    if e.contains("password is required")
        || e.contains("is not allowed")
        || e.contains("is not in the sudoers")
        || e.contains("may not run")
    {
        Some(false)
    } else {
        None // e.g. "you must have a tty", runuser missing
    }
}

/// May `name` use sudo? Asked from sudo itself (`sudo -l -U`, as root), so the
/// page tells the truth on every distribution; `None` if sudo can't say.
pub(crate) async fn sudo_allowed(name: &str) -> Option<bool> {
    let out = host::output("sudo", &["-n", "-l", "-U", name], None).await?;
    parse_sudo_list(&out.stdout, &out.stderr)
}

/// Does this answer of `sudo -l -U` let the account run each command as root? A rule for
/// some commands is no way to root.
pub(crate) fn sudo_gives_root(stdout: &str) -> bool {
    let Some((_, rules)) = stdout.split_once("may run the following commands") else { return false };
    rules.lines().skip(1).any(|l| {
        let Some((who, what)) = l.trim().strip_prefix('(').and_then(|l| l.split_once(')')) else { return false };
        let who: Vec<&str> = who.split(':').next().unwrap_or("").split(',').map(str::trim).collect();
        let root = who.iter().any(|w| ["ALL", "root"].contains(w)) && !who.contains(&"!root");
        root && what.split(',').any(|c| c.trim().rsplit(": ").next() == Some("ALL"))
    })
}

/// [`sudo_gives_root`] for `name`; `None` when sudo does not tell.
async fn becomes_root(name: &str) -> Option<bool> {
    let out = host::output("sudo", &["-n", "-l", "-U", name], None).await?;
    parse_sudo_list(&out.stdout, &out.stderr).map(|some| some && sudo_gives_root(&out.stdout))
}

pub(crate) fn parse_sudo_list(stdout: &str, stderr: &str) -> Option<bool> {
    let all = format!("{stdout}\n{stderr}");
    if all.contains("is not allowed to run sudo") {
        Some(false)
    } else if all.contains("may run the following commands") {
        Some(true)
    } else {
        None
    }
}

// ------------------------------------------------------------------ sudoers

/// One `NOPASSWD` rule found in a sudoers file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NopasswdRule {
    /// The user list as written: a user, `%group`, a `User_Alias` or a list.
    pub who: String,
    /// The users and `%groups` the rule is for, with each `User_Alias`
    /// replaced by its members and each list split (1.2.0 audit).
    pub members: Vec<String>,
    pub file: String,
    pub line: String,
}

/// Sudoers text as logical lines, without comments, read as sudo reads it
/// (1.2.0 re-audit): a `\` at the end of a line continues it, but not at the
/// end of a comment. A `#` before a digit is a user or group id (`#1000`), and
/// `\#` or a `#` in quotes is a plain character. `#include`, `#includedir` and
/// their `@` forms name a file for one line; the caller reads the folder itself.
fn sudoers_lines(text: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    for l in text.lines() {
        if cur.trim().is_empty() && l.trim_start().starts_with("@include") {
            cur.clear();
            continue;
        }
        let (body, continues) = sudoers_line(l);
        cur.push_str(body.trim());
        if continues {
            cur.push(' ');
            continue;
        }
        out.push(std::mem::take(&mut cur).trim().to_string());
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

/// One physical line: its text without a comment, and whether it continues.
fn sudoers_line(l: &str) -> (&str, bool) {
    let b = l.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' if l[i + 1..].trim().is_empty() => return (&l[..i], true),
            b'\\' => i += 1,
            // A quote without its end on this line is a plain character.
            b'"' => i += l[i + 1..].find('"').map_or(0, |n| n + 1),
            b'#' => {
                let id = b.get(i + 1) == Some(&b'-');
                if !b.get(i + 1 + usize::from(id)).is_some_and(u8::is_ascii_digit) {
                    return (&l[..i], false);
                }
            }
            _ => {}
        }
        i += 1;
    }
    (l, false)
}

/// Is this logical line a rule, not a `Defaults` or an alias definition? Only
/// the start of the line decides: a rule may name an alias.
fn is_rule(l: &str) -> bool {
    let first = l.split_whitespace().next().unwrap_or("");
    let alias = ["User_Alias", "Runas_Alias", "Host_Alias", "Cmnd_Alias", "Cmd_Alias"].contains(&first);
    let defaults = first.strip_prefix("Defaults").is_some_and(|r| r.is_empty() || r.starts_with([':', '@', '>', '!']));
    !first.is_empty() && !alias && !defaults
}

/// `User_Alias` definitions: `User_Alias A = x, %g : B = y` gives A and B.
fn user_aliases(text: &str) -> std::collections::HashMap<String, Vec<String>> {
    let mut out = std::collections::HashMap::new();
    for l in sudoers_lines(text) {
        let Some(rest) = l.strip_prefix("User_Alias").filter(|r| r.starts_with(char::is_whitespace)) else { continue };
        for def in rest.split(':') {
            if let Some((name, list)) = def.split_once('=') {
                let members = list.split(',').map(|m| m.trim().to_string()).filter(|m| !m.is_empty()).collect();
                out.insert(name.trim().to_string(), members);
            }
        }
    }
    out
}

/// The users and groups a user list names, aliases replaced (nested ones too,
/// to a depth of 8). Negated entries (`!name`) are left out.
fn expand_users(who: &str, aliases: &std::collections::HashMap<String, Vec<String>>) -> Vec<String> {
    fn go(item: &str, aliases: &std::collections::HashMap<String, Vec<String>>, depth: u8, out: &mut Vec<String>) {
        let item = item.trim();
        if item.is_empty() || item.starts_with('!') {
            return;
        }
        match aliases.get(item) {
            Some(members) if depth < 8 => members.iter().for_each(|m| go(m, aliases, depth + 1, out)),
            Some(_) => {}
            None => out.push(item.to_string()),
        }
    }
    let mut out = vec![];
    who.split(',').for_each(|i| go(i, aliases, 0, &mut out));
    out
}

/// `NOPASSWD` rules in sudoers text (comments, `Defaults` and alias lines
/// ignored), with the `User_Alias` definitions in the same text (tests: the
/// helper reads every file at once with [`nopasswd_rules_in`]).
#[cfg(test)]
pub fn nopasswd_rules(text: &str, file: &str) -> Vec<NopasswdRule> {
    rules_with(text, file, &user_aliases(text))
}

fn rules_with(text: &str, file: &str, aliases: &std::collections::HashMap<String, Vec<String>>) -> Vec<NopasswdRule> {
    sudoers_lines(text)
        .into_iter()
        .filter(|l| is_rule(l) && l.contains("NOPASSWD"))
        .filter_map(|l| {
            // The user list ends at the first space (a list has no spaces
            // after commas in most files; `a, b` is joined here).
            let who: String = {
                let mut w = String::new();
                for part in l.split_whitespace() {
                    w.push_str(part);
                    if !part.ends_with(',') {
                        break;
                    }
                }
                w
            };
            (!who.is_empty()).then(|| NopasswdRule {
                members: expand_users(&who, aliases),
                who,
                file: file.to_string(),
                line: l.to_string(),
            })
        })
        .collect()
}

/// `NOPASSWD` rules in several sudoers files, `(path, text)`: a `User_Alias`
/// defined in one file counts in all of them (sudo reads them as one).
pub fn nopasswd_rules_in(files: &[(String, String)]) -> Vec<NopasswdRule> {
    let mut aliases = std::collections::HashMap::new();
    for (_, t) in files {
        aliases.extend(user_aliases(t));
    }
    files.iter().flat_map(|(f, t)| rules_with(t, f, &aliases)).collect()
}

/// Every `NOPASSWD` rule in `/etc/sudoers` and `/etc/sudoers.d/*`.
pub fn all_nopasswd_rules() -> Vec<NopasswdRule> {
    let mut files = vec![host::path("/etc/sudoers")];
    if let Ok(d) = std::fs::read_dir(host::path(SUDOERS_D)) {
        let mut v: Vec<PathBuf> = d.flatten().map(|e| e.path()).collect();
        v.sort();
        files.extend(v);
    }
    let texts: Vec<(String, String)> =
        files.iter().filter_map(|p| std::fs::read_to_string(p).ok().map(|t| (p.to_string_lossy().into_owned(), t))).collect();
    let mut rules = nopasswd_rules_in(&texts);
    let read = |p: &str| std::fs::read_to_string(host::path(p)).unwrap_or_default();
    let (users, groups) = (read("/etc/passwd"), read("/etc/group"));
    rules.iter_mut().flat_map(|r| &mut r.members).for_each(|m| *m = name_of_id(m, &users, &groups));
    rules
}

/// `#1000` and `%#27` as the account's or the group's name, when it has one.
fn name_of_id(member: &str, users: &str, groups: &str) -> String {
    let by_id = |db: &str, id: &str| {
        db.lines().find_map(|l| {
            let mut f = l.split(':');
            let name = f.next()?;
            (f.nth(1) == Some(id)).then(|| name.to_string())
        })
    };
    let found = match (member.strip_prefix('#'), member.strip_prefix("%#")) {
        (Some(id), _) => by_id(users, id),
        (_, Some(id)) => by_id(groups, id).map(|g| format!("%{g}")),
        _ => None,
    };
    found.unwrap_or_else(|| member.to_string())
}

/// Does `user` get passwordless sudo, directly, through a group, a list or a
/// `User_Alias`?
pub fn has_nopasswd(rules: &[NopasswdRule], user: &str, groups_of_user: &[String]) -> bool {
    rules
        .iter()
        .flat_map(|r| &r.members)
        .any(|m| m == user || m == "ALL" || m.strip_prefix('%').is_some_and(|g| groups_of_user.iter().any(|x| x == g)))
}

/// A sudoers line with each `NOPASSWD:` tag changed to `PASSWD:`. A name that
/// only contains the word (an alias) stays.
fn with_password(l: &str) -> String {
    const TAG: &str = "NOPASSWD";
    let mut out = String::with_capacity(l.len());
    let mut rest = l;
    while let Some(i) = rest.find(TAG) {
        let (before, after) = (&rest[..i], &rest[i + TAG.len()..]);
        let in_a_name = before.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_');
        out.push_str(before);
        out.push_str(if !in_a_name && after.trim_start().starts_with(':') { "PASSWD" } else { TAG });
        rest = after;
    }
    out + rest
}

/// Turn `user`'s own `NOPASSWD` lines in sudoers.d text into the same rules
/// with a password. The old line stays as a comment. The rule may be the only
/// one the account has, so it is never just removed. Returns the new text and
/// how many lines changed.
pub fn comment_out_user_nopasswd(text: &str, user: &str) -> (String, usize) {
    let mut n = 0;
    let mut out = String::with_capacity(text.len() + 64);
    for l in text.lines() {
        let t = l.trim();
        if !t.starts_with('#') && t.contains("NOPASSWD") && t.split_whitespace().next() == Some(user) {
            out.push_str("# disabled by TapKVM (passwordless sudo turned off): ");
            out.push_str(l);
            // As in `sudoers_text`: sudo asks for this account's own password.
            if n == 0 {
                out.push_str(&format!("\nDefaults:{user} !targetpw, !rootpw"));
            }
            out.push('\n');
            out.push_str(&with_password(l));
            n += 1;
        } else {
            out.push_str(l);
        }
        out.push('\n');
    }
    (out, n)
}

fn groups_of(name: &str) -> Vec<String> {
    // `id -Gn` would need a subprocess; /etc/group is enough for local accounts.
    std::fs::read_to_string(host::path("/etc/group"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            (f.len() >= 4 && f[3].split(',').any(|m| m == name)).then(|| f[0].to_string())
        })
        .collect()
}

/// Passwordless sudo on or off for one local account. Turning it on also adds
/// the account to the `sudo` group. Each change is validated with `visudo -c`
/// and rolled back if sudo would reject it, so sudo can never be broken.
pub async fn set_sudo_nopasswd(name: &str, on: bool) -> Res {
    let u = user(name)?;
    anyhow::ensure!(u.uid != 0, "root does not use sudo");
    anyhow::ensure!(is_login_user(&u), "'{name}' is not a login account");
    if on {
        grant_sudo(name).await?;
        write_own_rule(name, true).await?;
    } else {
        // Keep sudo with a password if TapKVM gave sudo (one file, D111).
        if own_sudoers_file(name).exists() || old_sudoers_files(name).iter().any(|p| p.exists()) {
            write_own_rule(name, false).await?;
        }
        // Rules others wrote (e.g. Raspberry Pi Imager's 010_pi-nopasswd): the
        // same rights with a password, then validate the whole set.
        let mut changed: Vec<(PathBuf, String)> = vec![];
        if let Ok(d) = std::fs::read_dir(host::path(SUDOERS_D)) {
            for p in d.flatten().map(|e| e.path()) {
                let Ok(text) = std::fs::read_to_string(&p) else { continue };
                let (new, n) = comment_out_user_nopasswd(&text, name);
                if n > 0 {
                    std::fs::write(&p, new)?;
                    changed.push((p, text));
                }
            }
        }
        if let Err(e) = run("visudo", &["-c"], 20).await {
            for (p, old) in &changed {
                let _ = std::fs::write(p, old);
            }
            anyhow::bail!("sudo rejected the change (reverted): {e}");
        }
    }
    // Ask sudo what it actually does now (D111); reading rule text missed the
    // file-order bug. Fall back to the rules only if sudo can't be asked.
    let (still, checked) = match sudo_effective_nopasswd(name).await {
        Some(v) => (v, "sudo"),
        None => (has_nopasswd(&all_nopasswd_rules(), name, &groups_of(name)), "rules"),
    };
    anyhow::ensure!(
        still == on,
        "passwordless sudo is still {} for {name}. Another rule wins: one in /etc/sudoers, a group rule, or a file in /etc/sudoers.d that sorts after zz-tapkvm-{name}. Change it by hand.",
        if still { "on" } else { "off" }
    );
    Ok(json!({ "name": name, "nopasswd": on, "checked": checked }))
}

fn set_mode(p: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode))
}

/// Local accounts (`/etc/passwd`).
fn passwd() -> Vec<Passwd> {
    parse_passwd(&std::fs::read_to_string(host::path("/etc/passwd")).unwrap_or_default())
}

fn user(name: &str) -> anyhow::Result<Passwd> {
    passwd().into_iter().find(|p| p.name == name).ok_or_else(|| anyhow::anyhow!("no such user '{name}'"))
}

/// Members of a group (`/etc/group`).
fn group_members(group: &str) -> Vec<String> {
    std::fs::read_to_string(host::path("/etc/group"))
        .unwrap_or_default()
        .lines()
        .find(|l| l.starts_with(&format!("{group}:")))
        .and_then(|l| l.split(':').nth(3))
        .map(|m| m.split(',').filter(|s| !s.is_empty()).map(String::from).collect())
        .unwrap_or_default()
}

/// Login accounts with passwordless sudo, for the Linux users list.
pub fn nopasswd_users() -> Vec<String> {
    let rules = all_nopasswd_rules();
    passwd()
        .iter()
        .filter(|p| is_login_user(p) && p.uid != 0)
        .filter(|p| has_nopasswd(&rules, &p.name, &groups_of(&p.name)))
        .map(|p| p.name.clone())
        .collect()
}

// -------------------------------------------------------------------- probe

/// Stands for a file in [`HANDLED`]: it "exists" while the newest installed kernel runs.
pub const NEWEST_KERNEL: &str = "newest-kernel";

/// Lynis findings TapKVM's own setup already answers: (test ID, words in the
/// finding, the file that answers it, why). While the file exists the
/// finding is listed under `handled` with the reason instead of as open.
const HANDLED: &[(&str, &str, &str, &str)] = &[
    (
        "KRNL-5830",
        "eboot",
        NEWEST_KERNEL,
        "The newest installed kernel runs. Lynis takes the kernel files of another processor type for a newer kernel.",
    ),
    (
        "DEB-0880",
        "jail.local",
        crate::netd_hardening::FAIL2BAN_FILE,
        "TapKVM keeps its fail2ban settings in /etc/fail2ban/jail.d/tapkvm.local. fail2ban reads that file last and updates \
     never change it, so copying jail.conf to jail.local adds nothing (it would only freeze today's defaults).",
    ),
];

/// Why `id`/`text` is already answered by TapKVM, if it is.
fn handled_why(id: &str, text: &str, exists: &impl Fn(&str) -> bool) -> Option<&'static str> {
    HANDLED.iter().find(|(i, words, file, _)| *i == id && text.contains(words) && exists(file)).map(|h| h.3)
}

/// Move the findings TapKVM already answers from `findings` to `handled`
/// (each with `why`).
pub fn mark_handled(report: &mut Value, exists: impl Fn(&str) -> bool) {
    let Some(all) = report["findings"].as_array().cloned() else { return };
    let (mut open, mut handled) = (vec![], vec![]);
    for mut f in all {
        match handled_why(f["id"].as_str().unwrap_or(""), f["text"].as_str().unwrap_or(""), &exists) {
            Some(why) => {
                f["why"] = json!(why);
                handled.push(f);
            }
            None => open.push(f),
        }
    }
    report["findings"] = json!(open);
    report["handled"] = json!(handled);
}

/// Does this system file exist (through the helper's path seam)?
fn system_file_exists(p: &str) -> bool {
    if p == NEWEST_KERNEL {
        return crate::netd_hardening::newest_kernel_runs();
    }
    host::path(p).exists()
}

/// Lynis report (`key=value` lines; lists as `key[]=value`). Findings TapKVM
/// already answers ([`HANDLED`]) don't count.
pub fn parse_lynis_report(text: &str, exists: impl Fn(&str) -> bool) -> Value {
    let mut index = None;
    let mut ended = None;
    let mut warnings = vec![];
    let mut suggestions = 0usize;
    for l in text.lines() {
        if let Some(v) = l.strip_prefix("hardening_index=") {
            index = v.trim().parse::<u32>().ok();
        } else if let Some(v) = l.strip_prefix("report_datetime_end=") {
            ended = Some(v.trim().to_string());
        } else if let Some(v) = l.strip_prefix("warning[]=") {
            // TEST-ID|text|details|solution|
            let f: Vec<&str> = v.split('|').collect();
            let (id, text) = (f.first().copied().unwrap_or(""), f.get(1).copied().unwrap_or(""));
            if handled_why(id, text, &exists).is_none() {
                warnings.push(json!({ "id": id, "text": text }));
            }
        } else if let Some(v) = l.strip_prefix("suggestion[]=") {
            let f: Vec<&str> = v.split('|').collect();
            if handled_why(f.first().copied().unwrap_or(""), f.get(1).copied().unwrap_or(""), &exists).is_none() {
                suggestions += 1;
            }
        }
    }
    json!({ "hardening_index": index, "finished": ended, "warnings": warnings, "suggestions": suggestions })
}

/// The whole Lynis report for the results page (D99): what was scanned and
/// every finding. Lynis writes `warning[]=` and `suggestion[]=` lines as
/// `TEST-ID|finding|details|solution|`; `-` means "none".
pub fn parse_lynis_full(text: &str) -> Value {
    let mut meta = serde_json::Map::new();
    let mut findings = vec![];
    let mut tests = 0usize;
    let dash = |s: &str| if s.trim() == "-" { String::new() } else { s.trim().to_string() };
    for l in text.lines() {
        if let Some((k, v)) = l.split_once('=') {
            match k {
                "warning[]" | "suggestion[]" => {
                    let f: Vec<&str> = v.split('|').collect();
                    findings.push(json!({
                        "kind": if k == "warning[]" { "warning" } else { "suggestion" },
                        "id": dash(f.first().copied().unwrap_or("")),
                        "text": dash(f.get(1).copied().unwrap_or("")),
                        "details": dash(f.get(2).copied().unwrap_or("")),
                        "solution": dash(f.get(3).copied().unwrap_or("")),
                    }));
                }
                "tests_executed" => tests = v.split('|').filter(|t| !t.is_empty()).count(),
                "hardening_index"
                | "report_datetime_start"
                | "report_datetime_end"
                | "lynis_version"
                | "os_name"
                | "os_version"
                | "hostname"
                | "linux_kernel_release" => {
                    meta.insert(k.to_string(), json!(v.trim()));
                }
                _ => {}
            }
        }
    }
    json!({ "meta": meta, "tests_executed": tests, "findings": findings })
}

/// Findings of `cur` that `prev` didn't have, and the other way round
/// (keyed by test ID + text, so a reworded finding counts as changed).
pub fn compare_findings(cur: &Value, prev: &Value) -> Value {
    let key =
        |f: &Value| format!("{}|{}|{}", f["kind"].as_str().unwrap_or(""), f["id"].as_str().unwrap_or(""), f["text"].as_str().unwrap_or(""));
    let set = |r: &Value| -> Vec<Value> { r["findings"].as_array().cloned().unwrap_or_default() };
    let (c, p) = (set(cur), set(prev));
    let pk: std::collections::HashSet<String> = p.iter().map(key).collect();
    let ck: std::collections::HashSet<String> = c.iter().map(key).collect();
    json!({
        "new": c.iter().filter(|f| !pk.contains(&key(f))).collect::<Vec<_>>(),
        "resolved": p.iter().filter(|f| !ck.contains(&key(f))).collect::<Vec<_>>(),
    })
}

/// Is Lynis available (the official copy or the distribution's package)?
async fn lynis_present() -> bool {
    crate::netd_lynis::installed_version().is_some() || installed("lynis").await
}

/// The Lynis page (D99, D101): installed version, the kept scans (newest 20)
/// with their scores, the chosen report (`id`, default the newest) parsed and
/// raw, and what changed since the scan before it.
pub async fn lynis_report(id: Option<i64>) -> Res {
    let ids = crate::netd_lynis::list_reports();
    let read = |i: i64| std::fs::read_to_string(crate::netd_lynis::report_path(i)).ok();
    // Reports from before the history existed: the system's last report.
    let (sel, raw) = match id.or(ids.first().copied()) {
        Some(i) => (Some(i), read(i)),
        None => (None, std::fs::read_to_string(host::path(LYNIS_REPORT)).ok()),
    };
    // Findings TapKVM already answers are listed apart, with the reason.
    let full = |t: &str| {
        let mut r = parse_lynis_full(t);
        mark_handled(&mut r, system_file_exists);
        r
    };
    let report = raw.as_deref().map(full);
    let prev = sel.and_then(|i| ids.iter().copied().find(|x| *x < i)).and_then(read).map(|t| full(&t));
    let history: Vec<Value> = ids
        .iter()
        .filter_map(|i| {
            let r = full(&read(*i)?);
            let n = |k: &str| r["findings"].as_array().map_or(0, |a| a.iter().filter(|f| f["kind"] == k).count());
            Some(json!({ "id": i, "hardening": r["meta"]["hardening_index"], "version": r["meta"]["lynis_version"], "warnings": n("warning"), "suggestions": n("suggestion") }))
        })
        .collect();
    let official = crate::netd_lynis::installed_version();
    Ok(json!({
        "installed": lynis_present().await,
        "official": official,
        "running": host::path(LYNIS_RUNNING).exists(),
        "selected": sel,
        "history": history,
        "compare": match (&report, &prev) { (Some(c), Some(p)) => compare_findings(c, p), _ => Value::Null },
        "report": report,
        // At most 2 MB (a report is about 100 kB).
        "raw": raw.filter(|r| r.len() <= 2 << 20),
    }))
}

/// Delete a kept report (D101), and Lynis's own copy if it is the same report.
pub fn lynis_delete(id: i64) -> Res {
    let p = crate::netd_lynis::report_path(id);
    anyhow::ensure!(p.is_file(), "no such report");
    let last = host::path(LYNIS_REPORT);
    let same = std::fs::read(&last).is_ok_and(|l| std::fs::read(&p).is_ok_and(|k| k == l));
    if same {
        std::fs::remove_file(last)?;
    }
    std::fs::remove_file(p)?;
    Ok(json!({ "deleted": id }))
}

/// The installed package, for the Lynis updater.
pub async fn installed_pkg(pkg: &str) -> bool {
    installed(pkg).await
}

/// Is a package installed? Asked of whichever package manager this system has.
async fn installed(pkg: &str) -> bool {
    match host::package_manager() {
        "apt" => run("dpkg-query", &["-W", "-f=${Status}", pkg], 10).await.is_ok_and(|s| s.contains("install ok installed")),
        "dnf" => run("rpm", &["-q", pkg], 10).await.is_ok(),
        "pacman" => run("pacman", &["-Q", pkg], 10).await.is_ok(),
        _ => false,
    }
}

/// A plain package name (it becomes an argument of the package manager).
pub fn valid_package(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 64
        && p.as_bytes()[0].is_ascii_alphanumeric()
        && p.bytes().all(|c| c.is_ascii_alphanumeric() || b"+-._".contains(&c))
}

/// The install command of this system's package manager, for `pkgs`.
pub fn install_command(pm: &str, pkgs: &[&str]) -> Option<(&'static str, Vec<String>)> {
    let (prog, head): (&str, &[&str]) = match pm {
        // Wait for another apt run (the daily check, unattended-upgrades) instead of failing at once.
        "apt" => ("apt-get", &["-y", "-q", "-o", "DPkg::Lock::Timeout=300", "install"]),
        "dnf" => (crate::modules::dnf_program(), &["-y", "install"]),
        "pacman" => ("pacman", &["-S", "--needed", "--noconfirm"]),
        _ => return None,
    };
    Some((prog, head.iter().chain(pkgs.iter()).map(|s| s.to_string()).collect()))
}

/// Environment for package runs TapKVM starts itself (D119): nothing may stop
/// to ask a question (no one is there to answer), needrestart only lists (it
/// must not restart TapKVM or the network mid-install), apt-listbugs stays quiet.
pub const QUIET_PKG_ENV: &[(&str, &str)] =
    &[("DEBIAN_FRONTEND", "noninteractive"), ("NEEDRESTART_MODE", "l"), ("NEEDRESTART_SUSPEND", "1"), ("APT_LISTBUGS_FRONTEND", "none")];

/// Install packages from the system's own repositories (names must be plain
/// package names: they are arguments, never a shell line).
pub async fn install_packages(pkgs: &[&str]) -> Res {
    anyhow::ensure!(pkgs.iter().all(|p| valid_package(p)), "not a package name");
    let pm = host::package_manager();
    let (prog, args) =
        install_command(pm, pkgs).ok_or_else(|| anyhow::anyhow!("no supported package manager on this system (apt, dnf/yum, pacman)"))?;
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let _one = crate::netd_packages::claim_waiting("an installation").await?;
    host::run_env(prog, &args, QUIET_PKG_ENV, 900).await?;
    Ok(json!({ "installed": pkgs }))
}

/// The command that removes packages (and, on apt, their config files).
pub fn remove_command(pm: &str, pkgs: &[&str]) -> Option<(&'static str, Vec<String>)> {
    let (prog, head): (&str, &[&str]) = match pm {
        "apt" => ("apt-get", &["-y", "-q", "-o", "DPkg::Lock::Timeout=300", "purge"]),
        "dnf" => (crate::modules::dnf_program(), &["-y", "remove"]),
        "pacman" => ("pacman", &["-R", "--noconfirm"]),
        _ => return None,
    };
    Some((prog, head.iter().chain(pkgs.iter()).map(|s| s.to_string()).collect()))
}

/// Remove packages TapKVM installed (D119). Never more than the names given:
/// no autoremove, so nothing else the system relies on goes with them.
pub async fn remove_packages(pkgs: &[&str]) -> Res {
    anyhow::ensure!(pkgs.iter().all(|p| valid_package(p)), "not a package name");
    let pm = host::package_manager();
    let (prog, args) = remove_command(pm, pkgs).ok_or_else(|| anyhow::anyhow!("no supported package manager on this system"))?;
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let _one = crate::netd_packages::claim_waiting("the removal of a package").await?;
    host::run_env(prog, &args, QUIET_PKG_ENV, 600).await?;
    Ok(json!({ "removed": pkgs }))
}

/// Remove the first-run admin password file (the server only asks once that
/// password has been changed).
pub fn remove_first_run_file() -> Res {
    match std::fs::remove_file(host::path(FIRST_RUN_CREDENTIALS)) {
        Ok(()) => Ok(json!({ "removed": true })),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({ "removed": false })),
        Err(e) => Err(e.into()),
    }
}

/// The system's own automatic updates: for the check here, and for System > Jobs (D197).
pub async fn auto_updates() -> Value {
    // Which package manager, and whether its automatic updates are on (G19):
    // Debian/Ubuntu unattended-upgrades, which runs from apt's two daily timers
    // (some SBC images disable or mask them to save SD writes); Fedora/EL's
    // dnf-automatic timer; Arch has none.
    // `fixable`: the Fix button can switch them on here.
    let pm = host::package_manager();
    let mut timers_off: Vec<&str> = vec![];
    let (unattended, auto_on, fixable) = match pm {
        "dnf" => {
            let on = unit_enabled("dnf5-automatic.timer").await
                || unit_enabled("dnf-automatic.timer").await
                || unit_enabled("dnf-automatic-install.timer").await;
            (on, on, true)
        }
        "pacman" => (false, false, false),
        _ => {
            for t in APT_TIMERS {
                if !unit_enabled(t).await {
                    timers_off.push(t);
                }
            }
            let conf = std::fs::read_to_string(host::path(AUTO_UPGRADES)).map(|t| t.contains("Unattended-Upgrade \"1\"")).unwrap_or(false);
            (installed("unattended-upgrades").await, conf && timers_off.is_empty(), true)
        }
    };
    json!({ "installed": unattended, "enabled": unattended && auto_on, "pm": pm, "fixable": fixable, "timers_off": timers_off })
}

/// Facts for the compliance checks. Each part is best effort: a failing probe
/// reports `null` (shown as "unknown") instead of failing the whole page.
pub async fn probe() -> Res {
    let sshd = crate::netd_admin::sshd_effective().await.ok();
    // D84. `tapkvm`: our own rules are in force; `has_input_filter`: some input
    // filter is (ours or another); `nft`: a firewall tool that works exists.
    let fw_backend = crate::netd_firewall::backend().await;
    let fw_ours = crate::netd_firewall::active().await;
    let other_filter = run("nft", &["list", "ruleset"], 10).await.ok().map(|r| r.contains("hook input"));
    let firewall = json!({
        "nft": fw_backend.is_some(),
        "backend": fw_backend.map(crate::netd_firewall::Backend::name),
        "tapkvm": fw_ours,
        "has_input_filter": if fw_ours { Some(true) } else if fw_backend.is_some() { Some(other_filter.unwrap_or(false)) } else { None },
    });
    let mut wifi_blocked = Value::Null;
    if let Ok(d) = std::fs::read_dir(host::path("/sys/class/rfkill")) {
        for e in d.flatten() {
            let p = e.path();
            if std::fs::read_to_string(p.join("type")).map(|t| t.trim() == "wlan").unwrap_or(false) {
                let soft = std::fs::read_to_string(p.join("soft")).map(|t| t.trim() == "1").unwrap_or(false);
                let hard = std::fs::read_to_string(p.join("hard")).map(|t| t.trim() == "1").unwrap_or(false);
                wifi_blocked = json!({ "soft": soft, "hard": hard, "chosen": soft && wifi_not_wanted() });
            }
        }
    }
    let lynis_installed = lynis_present().await;
    // Lynis's last report, or the newest kept one after a delete.
    let lynis = std::fs::read_to_string(host::path(LYNIS_REPORT))
        .ok()
        .or_else(|| std::fs::read_to_string(crate::netd_lynis::report_path(*crate::netd_lynis::list_reports().first()?)).ok())
        .map(|t| parse_lynis_report(&t, system_file_exists));
    Ok(json!({
        "sshd": sshd,
        "nopasswd_users": nopasswd_users(),
        "unattended_upgrades": auto_updates().await,
        "firewall": firewall,
        "wifi_blocked": wifi_blocked,
        "busy": busy(),
        "fix_results": fix_results(),
        "default_passwords": default_passwords().await,
        "first_run_credentials": host::path(FIRST_RUN_CREDENTIALS).exists(),
        // D119: needrestart's last check (page, dashboard or daily job); a full scan is too slow here.
        "needrestart": crate::netd_tools::needrestart_cached(),
        "hardening": crate::netd_hardening::probe().await,
        "lynis": { "installed": lynis_installed, "running": host::path(LYNIS_RUNNING).exists(), "report": lynis },
    }))
}

// -------------------------------------------------------------------- default passwords

/// Where the installer writes the first admin password.
pub const FIRST_RUN_CREDENTIALS: &str = "/root/tapkvm-admin-credentials.txt";

/// Passwords that board images ship with, or that people set in a hurry. An
/// account's own name is tried as well. Kept short: each try costs a slow
/// password hash on a small board.
pub const WELL_KNOWN_PASSWORDS: &[&str] = &[
    "raspberry",
    "orangepi",
    "armbian",
    "1234",
    "12345678",
    "password",
    "admin",
    "root",
    "toor",
    "ubuntu",
    "debian",
    "radxa",
    "rock",
    "odroid",
    "khadas",
    "bananapi",
    "linaro",
    "changeme",
    // D134: the images of the other boards with profiles (DietPi, FriendlyElec,
    // BeagleBoard, Pine64, StarFive, Milk-V, NVIDIA's sample rootfs).
    "dietpi",
    "fa",
    "temppwd",
    "pine64",
    "starfive",
    "milkv",
    "nvidia",
];

/// From `/etc/shadow`: accounts that can sign in with **no** password, and
/// the name and hash of every account that has one (locked accounts, `!` or
/// `*`, are left out).
pub fn shadow_accounts(shadow: &str) -> (Vec<String>, Vec<(String, String)>) {
    let (mut empty, mut with) = (Vec::new(), Vec::new());
    for line in shadow.lines() {
        let mut f = line.split(':');
        let (Some(name), Some(hash)) = (f.next(), f.next()) else { continue };
        if name.is_empty() || name.starts_with('#') {
            continue;
        }
        if hash.is_empty() {
            empty.push(name.to_string());
        } else if !hash.starts_with('!') && !hash.starts_with('*') {
            // Every hash crypt knows, the old DES kind (no `$`) too (1.2.0 audit).
            with.push((name.to_string(), hash.to_string()));
        }
    }
    (empty, with)
}

/// The names among `accounts` whose password is one of `candidates` or the
/// account's own name. The hashing is done by the system's own `crypt` (through
/// perl, which every Debian-family system has), because it knows every hash
/// format the system uses (yescrypt included). Hashes and candidates go in on
/// standard input, never on a command line. `None` = couldn't be checked here.
pub async fn weak_accounts(accounts: &[(String, String)], candidates: &[&str]) -> Option<Vec<String>> {
    if accounts.is_empty() {
        return Some(vec![]);
    }
    const SCRIPT: &str = r#"my(@h,@p);while(<STDIN>){chomp;my($t,@f)=split /\t/;if($t eq "H"){push @h,[@f]}elsif($t eq "P"){push @p,$f[0]}}for my $e(@h){for my $p(@p,$e->[0]){my $c=crypt($p,$e->[1]);if(defined $c&&$c eq $e->[1]){print "$e->[0]\n";last}}}print "done\n";"#;
    let mut input = String::new();
    for (name, hash) in accounts {
        if name.contains(['\t', '\n']) || hash.contains(['\t', '\n']) {
            continue;
        }
        input.push_str(&format!("H\t{name}\t{hash}\n"));
    }
    for p in candidates {
        input.push_str(&format!("P\t{p}\n"));
    }
    let out = host::run_input("perl", &["-e", SCRIPT], &input, 120).await.ok()?;
    let text = out.stdout;
    // Without the last line the script didn't finish: no answer rather than a wrong one.
    text.lines().any(|l| l == "done").then(|| text.lines().filter(|l| *l != "done").map(String::from).collect())
}

/// Linux accounts with no password or a well-known one. The answer is kept
/// until `/etc/shadow` changes, so opening the page again costs nothing.
async fn default_passwords() -> Value {
    static CACHE: std::sync::Mutex<Option<(std::time::SystemTime, Value)>> = std::sync::Mutex::new(None);
    let Ok(mtime) = std::fs::metadata(host::path("/etc/shadow")).and_then(|m| m.modified()) else { return Value::Null };
    if let Some((t, v)) = CACHE.lock().unwrap().as_ref()
        && *t == mtime
    {
        return v.clone();
    }
    let Ok(shadow) = std::fs::read_to_string(host::path("/etc/shadow")) else { return Value::Null };
    let (empty, with) = shadow_accounts(&shadow);
    let v = match weak_accounts(&with, WELL_KNOWN_PASSWORDS).await {
        Some(weak) => json!({ "empty": empty, "well_known": weak }),
        // No perl here: the accounts without any password are still known.
        None => json!({ "empty": empty, "well_known": Value::Null }),
    };
    *CACHE.lock().unwrap() = Some((mtime, v.clone()));
    v
}

// -------------------------------------------------------------------- fixes

/// G18: may passwordless sudo be turned off for an account? Only when the
/// account has a password: otherwise sudo would ask for one it can't give.
pub fn sudo_off_refusal(has_password: bool) -> Option<&'static str> {
    (!has_password).then_some("it has no password, so sudo would stop working (set a password first)")
}

/// G18: may an account with a default (or no) password be locked? Locking
/// keeps SSH key logins but ends password use, so refuse when the password is
/// the only way in or what its sudo asks for.
pub fn lock_refusal(uid: u32, keys: usize, sudo: bool, nopasswd: bool) -> Option<&'static str> {
    if keys == 0 {
        Some("it has no SSH key, so the password is its only way in (set a new password instead)")
    } else if uid != 0 && sudo && !nopasswd {
        Some("its sudo asks for this password (set a new password instead)")
    } else {
        None
    }
}

/// May root's sign-in over SSH change to `to`? For "prohibit-password", root has a key, or
/// another account can sign in and become root with sudo. For "no", only the other account counts.
/// `password_auth`: the value the same request sets, if any.
pub async fn root_login_allowed(password_auth: Option<bool>, to: &str) -> anyhow::Result<()> {
    let off = to == "no";
    let eff = run("sshd", &["-T"], 10).await.unwrap_or_default();
    let get = |k: &str| eff.lines().find_map(|l| l.split_once(' ').filter(|(n, _)| *n == k).map(|(_, v)| v.trim()));
    if get("permitrootlogin").is_some_and(|v| v == "no" || (!off && v != "yes")) {
        return Ok(()); // already off
    }
    let password_auth = password_auth.unwrap_or(get("passwordauthentication") == Some("yes"));
    let shadow = std::fs::read_to_string(host::path("/etc/shadow")).unwrap_or_default();
    let (_, with) = shadow_accounts(&shadow);
    let nopasswd = nopasswd_users();
    let sudoers = group_members(sudo_group());
    for u in passwd().iter().filter(|u| is_login_user(u)) {
        let key = crate::netd_admin::read_keys(u).is_ok_and(|k| !k.is_empty());
        if u.uid == 0 {
            if key && !off {
                return Ok(());
            }
            continue;
        }
        let password = with.iter().any(|(n, _)| *n == u.name);
        let signs_in = key || (password && password_auth);
        let sudo_works = password || nopasswd.contains(&u.name);
        if signs_in && sudo_works && becomes_root(&u.name).await.unwrap_or_else(|| sudoers.contains(&u.name)) {
            return Ok(());
        }
    }
    anyhow::ensure!(
        !off,
        "no other account can sign in and use sudo for all commands. Give an account an SSH key or a password, and sudo, first (System → Linux users & SSH)"
    );
    anyhow::bail!(
        "root has no SSH key, and no other account can sign in and use sudo for all commands. Add an SSH key for root first (System → Linux users & SSH)"
    )
}

/// G18 Fix "turn passwordless sudo off": for each account that has it and a password.
pub async fn sudo_nopasswd_off() -> Res {
    let shadow = std::fs::read_to_string(host::path("/etc/shadow")).unwrap_or_default();
    let (_, with) = shadow_accounts(&shadow);
    let (mut changed, mut kept) = (vec![], vec![]);
    for name in nopasswd_users() {
        match sudo_off_refusal(with.iter().any(|(n, _)| *n == name)) {
            Some(why) => kept.push(format!("{name}: {why}")),
            None => match set_sudo_nopasswd(&name, false).await {
                Ok(_) => changed.push(name),
                Err(e) => kept.push(format!("{name}: {e:#}")),
            },
        }
    }
    anyhow::ensure!(!changed.is_empty(), "nothing changed: {}", kept.join(". "));
    let mut m = format!(
        "sudo now asks for the password: {}. Scripts that run `sudo -n` as these accounts need another way in.",
        changed.join(", ")
    );
    if !kept.is_empty() {
        m.push_str(&format!(" Left as it was: {}.", kept.join(". ")));
    }
    Ok(json!({ "message": m }))
}

/// G18 Fix "lock accounts with a default password" (`usermod -L`): SSH keys
/// keep working where sshd uses PAM (Debian's default); refused where it doesn't.
pub async fn lock_default_password_accounts() -> Res {
    if let Ok(t) = run("sshd", &["-T"], 10).await {
        anyhow::ensure!(
            !t.lines().any(|l| l.trim() == "usepam no"),
            "sshd here does not use PAM, so a locked account cannot sign in with its key either. Set new passwords instead"
        );
    }
    let d = default_passwords().await;
    let names: Vec<String> = ["empty", "well_known"]
        .iter()
        .flat_map(|k| d[*k].as_array().cloned().unwrap_or_default())
        .filter_map(|v| v.as_str().map(String::from))
        .collect();
    anyhow::ensure!(!names.is_empty(), "no account has a default password now");
    let sudo = group_members(sudo_group());
    let nopw = nopasswd_users();
    let (mut locked, mut kept) = (vec![], vec![]);
    for name in names {
        let Ok(u) = user(&name) else { continue };
        let keys = crate::netd_admin::read_keys(&u).map(|k| k.len()).unwrap_or(0);
        match lock_refusal(u.uid, keys, u.uid == 0 || sudo.contains(&name), nopw.contains(&name)) {
            Some(why) => kept.push(format!("{name}: {why}")),
            None => match run("usermod", &["-L", &name], 20).await {
                Ok(_) => locked.push(name),
                Err(e) => kept.push(format!("{name}: {e:#}")),
            },
        }
    }
    anyhow::ensure!(!locked.is_empty(), "nothing locked: {}", kept.join(". "));
    let mut m = format!("Password sign-in locked for {} (SSH keys still work).", locked.join(", "));
    if !kept.is_empty() {
        m.push_str(&format!(" Left as it was: {}.", kept.join(". ")));
    }
    Ok(json!({ "message": m }))
}

const BUSY_DIR: &str = "/run/tapkvm-netd/busy";
/// How the last background fix of each kind ended: `{ok, error, at}`.
const RESULTS_DIR: &str = "/run/tapkvm-netd/fix-results";

/// Run a slow fix (package install) after replying; a marker file shows it as
/// busy on the page until it finishes. Refuses to start the same fix twice.
pub fn in_background<F>(id: &'static str, fut: F) -> Res
where
    F: std::future::Future<Output = Res> + Send + 'static,
{
    in_background_as(id, id, fut)
}

/// [`in_background`] for fixes that must not run at the same time: `lock`
/// names their common marker, and the fix is busy and reports under `id`.
pub fn in_background_as<F>(lock: &'static str, id: &str, fut: F) -> Res
where
    F: std::future::Future<Output = Res> + Send + 'static,
{
    use std::io::Write;
    let marker = host::path(BUSY_DIR).join(lock);
    std::fs::create_dir_all(host::path(BUSY_DIR))?;
    match std::fs::File::create_new(&marker) {
        Ok(mut f) => f.write_all(id.as_bytes())?,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let other = std::fs::read_to_string(&marker).unwrap_or_default();
            anyhow::ensure!(lock == id || other == id, "another installation is already running. Try again when it ends");
            anyhow::bail!("already running");
        }
        Err(e) => return Err(e.into()),
    }
    let id = id.to_string();
    host::spawn(async move {
        let r = fut.await;
        if let Err(e) = &r {
            tracing::warn!("compliance fix {id} failed: {e}");
        }
        record_result(&id, &r);
        let _ = std::fs::remove_file(marker);
    });
    Ok(json!({ "started": true }))
}

/// The outcome of a background fix, for the page and the audit trail (the
/// reply only said "started").
fn record_result(id: &str, r: &Res) {
    let dir = host::path(RESULTS_DIR);
    let _ = std::fs::create_dir_all(&dir);
    let rec = json!({ "ok": r.is_ok(), "error": r.as_ref().err().map(|e| format!("{e:#}")), "at": crate::db::unix_now() });
    let _ = std::fs::write(dir.join(id), rec.to_string());
}

/// At helper start: a fix or scan that was running when the helper stopped
/// died with it; its marker must not block the page forever.
pub fn clear_stale_markers() {
    let _ = std::fs::remove_dir_all(host::path(BUSY_DIR));
    let _ = std::fs::remove_file(host::path(LYNIS_RUNNING));
}

fn fix_results() -> Value {
    let mut m = serde_json::Map::new();
    for e in std::fs::read_dir(host::path(RESULTS_DIR)).into_iter().flatten().flatten() {
        if let Some(v) = std::fs::read_to_string(e.path()).ok().and_then(|t| serde_json::from_str(&t).ok()) {
            m.insert(e.file_name().to_string_lossy().into_owned(), v);
        }
    }
    Value::Object(m)
}

/// The markers of the running fixes. A shared marker is followed by the ID of
/// the fix that holds it.
fn busy() -> Vec<String> {
    let mut v = vec![];
    for e in std::fs::read_dir(host::path(BUSY_DIR)).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let id = std::fs::read_to_string(e.path()).unwrap_or_default();
        let other = id != name && crate::compliance::FIXES.contains(&id.as_str());
        v.push(name);
        if other {
            v.push(id);
        }
    }
    v
}

/// What the helper does in the background now: fixes, a Lynis scan, and the
/// system updates (D197).
pub fn work_now() -> Vec<String> {
    let mut v = busy();
    if host::path(LYNIS_RUNNING).exists() && !v.iter().any(|x| x == "lynis_scan") {
        v.push("lynis_scan".into());
    }
    if crate::netd_packages::running() {
        v.push("system_updates".into());
    }
    v
}

/// apt's timers that run unattended-upgrades (G19).
const APT_TIMERS: [&str; 2] = ["apt-daily.timer", "apt-daily-upgrade.timer"];

/// Is a systemd unit enabled? (`static` timers count: they are pulled in by another unit.)
pub async fn unit_enabled(unit: &str) -> bool {
    run("systemctl", &["is-enabled", unit], 10).await.is_ok_and(|s| matches!(s.trim(), "enabled" | "static" | "alias"))
}

/// Install and turn on automatic updates: Debian's unattended-upgrades (and
/// apt's timers it runs from) or Fedora/EL's dnf-automatic timer. Arch has no
/// supported way (the check says so).
pub async fn enable_unattended_upgrades() -> Res {
    let pm = host::package_manager();
    if pm == "dnf" {
        // dnf 5 (Fedora 41+) and dnf 4 name the package and its timer differently.
        if install_packages(&["dnf5-plugin-automatic"]).await.is_err() {
            install_packages(&["dnf-automatic"]).await?;
        }
        if host::path("/usr/lib/systemd/system/dnf5-automatic.timer").exists() {
            // dnf 5 only downloads unless told to apply; our own file, never an edit of the distribution's.
            let conf = host::path("/etc/dnf/dnf5-plugins/automatic.conf");
            if !conf.exists() {
                std::fs::create_dir_all(host::path("/etc/dnf/dnf5-plugins"))?;
                std::fs::write(&conf, "# Managed by TapKVM (Security checks page).\n[commands]\napply_updates = yes\n")?;
            }
            run("systemctl", &["enable", "--now", "dnf5-automatic.timer"], 60).await?;
        } else {
            run("systemctl", &["enable", "--now", "dnf-automatic-install.timer"], 60).await?;
        }
        return Ok(json!({ "enabled": true }));
    }
    anyhow::ensure!(pm == "apt", "this system has no supported automatic updates");
    if !installed("unattended-upgrades").await {
        install_packages(&["unattended-upgrades"]).await?;
    }
    std::fs::write(
        host::path(AUTO_UPGRADES),
        concat!(
            "// Managed by TapKVM (compliance page).\n",
            "APT::Periodic::Update-Package-Lists \"1\";\n",
            "APT::Periodic::Unattended-Upgrade \"1\";\n",
        ),
    )?;
    let _ = run("systemctl", &["enable", "--now", "unattended-upgrades"], 60).await;
    // Images that save SD writes mask these; without them nothing ever runs.
    for t in APT_TIMERS {
        let _ = run("systemctl", &["unmask", t], 30).await;
        run("systemctl", &["enable", "--now", t], 60).await?;
    }
    Ok(json!({ "enabled": true }))
}

/// Install Lynis: the official signed release (D101); offline, the
/// distribution's package so a scan still works (the daily job upgrades it
/// to the official copy once the internet is back).
pub async fn install_lynis() -> Res {
    match crate::netd_lynis::update(true).await {
        Ok(m) => Ok(json!({ "installed": true, "message": m })),
        Err(e) => {
            tracing::warn!("official Lynis not installed ({e:#}). TapKVM uses the package of the distribution");
            if !installed("lynis").await {
                install_packages(&["lynis"]).await?;
            }
            Ok(json!({ "installed": true, "message": format!("installed the distribution's Lynis (the official release failed: {e:#})") }))
        }
    }
}

/// Lynis's own lock file. A scan that was killed (the helper restarted during
/// an update, a power cut) leaves it behind, and Lynis then refuses every scan
/// with "another Lynis process is running".
const LYNIS_PID_FILES: &[&str] = &["/run/lynis.pid", "/var/run/lynis.pid"];

/// Is the lock stale? `pid_text`: the file's content; `cmdline`: the command
/// line of that process, if it still exists.
pub fn lynis_lock_stale(pid_text: &str, cmdline: Option<&str>) -> bool {
    match (pid_text.trim().parse::<u32>(), cmdline) {
        (Ok(_), Some(c)) => !c.contains("lynis"), // the number was reused by something else
        _ => true,                                // no such process, or not a number
    }
}

/// Remove Lynis's lock file when no Lynis process holds it.
pub fn clear_stale_lynis_lock() {
    for f in LYNIS_PID_FILES {
        let Ok(text) = std::fs::read_to_string(host::path(f)) else { continue };
        let cmd = text.trim().parse::<u32>().ok().and_then(|p| std::fs::read(host::path(&format!("/proc/{p}/cmdline"))).ok());
        let cmd = cmd.map(|b| String::from_utf8_lossy(&b).replace('\0', " "));
        if lynis_lock_stale(&text, cmd.as_deref()) && std::fs::remove_file(host::path(f)).is_ok() {
            tracing::info!("removed Lynis's stale lock {f} (its scan no longer runs)");
        }
    }
}

/// Start a Lynis scan in the background (several minutes on a Pi Zero). The
/// marker file shows "running" on the page; the report is read when it's done.
pub async fn start_lynis() -> Res {
    anyhow::ensure!(lynis_present().await, "Lynis is not installed");
    let running = host::path(LYNIS_RUNNING);
    anyhow::ensure!(!running.exists(), "a scan is already running");
    clear_stale_lynis_lock();
    std::fs::create_dir_all(host::path("/run/tapkvm-netd"))?;
    std::fs::write(&running, crate::db::unix_now().to_string())?;
    host::spawn(async move {
        // --cronjob: non-interactive, no colours; nice: keep streaming smooth.
        // The official copy runs from its own folder (D101).
        let r = match crate::netd_lynis::run_dir() {
            Some(d) => {
                let script = format!("cd '{}' && exec nice -n 15 ./lynis audit system --quick --cronjob --no-colors", d.display());
                run("sh", &["-c", &script], 3600).await
            }
            None => run("nice", &["-n", "15", "lynis", "audit", "system", "--quick", "--cronjob", "--no-colors"], 3600).await,
        };
        // Keep the report for the history and comparison.
        let r = r.and_then(|_| {
            crate::netd_lynis::keep_report(&host::path(LYNIS_REPORT)).map_err(|e| anyhow::anyhow!("the report was not kept: {e:#}"))
        });
        if let Err(e) = &r {
            tracing::warn!("Lynis scan failed: {e:#}");
        }
        record_result("lynis_scan", &r.map(|_| json!({})));
        let _ = std::fs::remove_file(running);
    });
    Ok(json!({ "started": true }))
}

/// What the owner wants from Wi-Fi: `WIFI` in install.env (D200, D220).
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WifiChoice {
    On,
    /// The radio is off, and only the setup hotspot turns it on.
    Hotspot,
    /// The radio stays off, also without a network (`--no-wifi`).
    Off,
}

impl WifiChoice {
    /// The value in install.env.
    pub fn saved(self) -> &'static str {
        match self {
            WifiChoice::On => "1",
            WifiChoice::Hotspot => "hotspot",
            WifiChoice::Off => "0",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            WifiChoice::On => "on",
            WifiChoice::Hotspot => "only for the setup hotspot",
            WifiChoice::Off => "off",
        }
    }
}

pub fn wifi_choice() -> WifiChoice {
    let text = std::fs::read_to_string(host::path("/etc/tapkvm/install.env")).unwrap_or_default();
    match text.lines().rev().find_map(|l| l.strip_prefix("WIFI=")) {
        Some("0") => WifiChoice::Off,
        Some("hotspot") => WifiChoice::Hotspot,
        _ => WifiChoice::On,
    }
}

/// The owner does not use Wi-Fi for the network.
pub fn wifi_not_wanted() -> bool {
    wifi_choice() != WifiChoice::On
}

/// Wi-Fi is off, and the owner wants it that way: no repair turns it on.
pub fn wifi_kept_off() -> bool {
    wifi_not_wanted()
        && std::fs::read_dir(host::path("/sys/class/rfkill")).into_iter().flatten().flatten().any(|e| {
            let is = |name: &str, want: &str| std::fs::read_to_string(e.path().join(name)).is_ok_and(|t| t.trim() == want);
            is("type", "wlan") && is("soft", "1")
        })
}

/// Unblock Wi-Fi (rfkill) now and on every boot (systemd-rfkill restores the
/// saved state, so the saved state is cleared too).
pub async fn unblock_wifi() -> Res {
    let _ = run("rfkill", &["unblock", "wifi"], 10).await;
    let _ = run("nmcli", &["radio", "wifi", "on"], 10).await;
    if let Ok(d) = std::fs::read_dir(host::path("/var/lib/systemd/rfkill")) {
        for e in d.flatten() {
            if e.file_name().to_string_lossy().ends_with(":wlan") {
                let _ = std::fs::write(e.path(), "0\n");
            }
        }
    }
    // Check, don't assume: a hard block (switch, firmware) stays.
    let still: Vec<String> = std::fs::read_dir(host::path("/sys/class/rfkill"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| std::fs::read_to_string(e.path().join("type")).is_ok_and(|t| t.trim() == "wlan"))
        .filter(|e| std::fs::read_to_string(e.path().join("soft")).is_ok_and(|t| t.trim() == "1"))
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    anyhow::ensure!(still.is_empty(), "Wi-Fi is still blocked ({}): check for a hardware switch or the Wi-Fi country", still.join(", "));
    Ok(json!({ "unblocked": true }))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PI: &str = "# created by Imager\nrpi ALL=(ALL) NOPASSWD: ALL\n";

    #[test]
    fn finds_nopasswd_rules_and_ignores_comments() {
        let r = nopasswd_rules(
            &format!("{PI}# bob ALL=(ALL) NOPASSWD: ALL\nDefaults !lecture\n%wheel ALL=(ALL) NOPASSWD: ALL\nalice ALL=(ALL) ALL\n"),
            "f",
        );
        assert_eq!(r.iter().map(|r| r.who.as_str()).collect::<Vec<_>>(), ["rpi", "%wheel"]);
        assert!(has_nopasswd(&r, "rpi", &[]));
        assert!(has_nopasswd(&r, "carol", &["wheel".into()]), "through a group");
        assert!(!has_nopasswd(&r, "alice", &["sudo".into()]));
    }

    #[test]
    fn turning_off_comments_out_only_that_users_lines() {
        let (t, n) = comment_out_user_nopasswd(&format!("{PI}rpi2 ALL=(ALL) NOPASSWD: ALL\n"), "rpi");
        assert_eq!(n, 1);
        assert!(t.contains("# disabled by TapKVM (passwordless sudo turned off): rpi ALL=(ALL) NOPASSWD: ALL"));
        assert!(t.lines().any(|l| l == "rpi2 ALL=(ALL) NOPASSWD: ALL"), "other users untouched");
        assert!(nopasswd_rules(&t, "f").iter().all(|r| r.who != "rpi"));
    }

    #[test]
    fn comparing_scans_shows_new_and_resolved_findings() {
        let a = parse_lynis_full("warning[]=KRNL-5830|Reboot needed|-|-|\nsuggestion[]=SSH-7408|Harden SSH|-|-|\n");
        let b = parse_lynis_full("suggestion[]=SSH-7408|Harden SSH|-|-|\nsuggestion[]=BANN-7126|Add a banner|-|-|\n");
        let d = compare_findings(&b, &a);
        assert_eq!(d["new"].as_array().unwrap().len(), 1);
        assert_eq!(d["new"][0]["id"], "BANN-7126");
        assert_eq!(d["resolved"][0]["id"], "KRNL-5830");
    }

    #[test]
    fn lynis_full_report_lists_every_finding() {
        let r = parse_lynis_full(
            "lynis_version=3.1.4\nhardening_index=63\ntests_executed=AUTH-9230|BOOT-5122|SSH-7408|\nwarning[]=SSH-7408|Insecure SSH setting|PermitRootLogin|Set it to no|\nsuggestion[]=BOOT-5122|Set a GRUB password|-|-|\n",
        );
        assert_eq!(r["meta"]["lynis_version"], "3.1.4");
        assert_eq!(r["tests_executed"], 3);
        assert_eq!(
            r["findings"][0],
            json!({"kind":"warning","id":"SSH-7408","text":"Insecure SSH setting","details":"PermitRootLogin","solution":"Set it to no"})
        );
        assert_eq!(r["findings"][1]["kind"], "suggestion");
        assert_eq!(r["findings"][1]["details"], "", "- means none");
    }

    /// Owner decision (1.0.14): Lynis' "copy jail.conf to jail.local" is
    /// answered by TapKVM's own jail file; it moves to `handled` with the
    /// reason while that file exists, and is open again when it doesn't.
    #[test]
    fn findings_tapkvm_already_answers_are_handled() {
        let text = "hardening_index=70\nsuggestion[]=DEB-0880|Copy /etc/fail2ban/jail.conf to jail.local to prevent it being changed by updates.|-|-|\nsuggestion[]=DEB-0880|Install fail2ban to automatically ban hosts|-|-|\nsuggestion[]=BOOT-5122|x|-|-|\n";
        let with = |exists: bool| move |p: &str| exists && p == crate::netd_hardening::FAIL2BAN_FILE;
        let mut r = parse_lynis_full(text);
        mark_handled(&mut r, with(true));
        let ids: Vec<&str> = r["findings"].as_array().unwrap().iter().map(|f| f["text"].as_str().unwrap()).collect();
        assert_eq!(ids, ["Install fail2ban to automatically ban hosts", "x"], "only the jail.local one moves");
        assert_eq!(r["handled"][0]["id"], "DEB-0880");
        assert!(r["handled"][0]["why"].as_str().unwrap().contains("jail.d/tapkvm.local"));
        let mut r = parse_lynis_full(text);
        mark_handled(&mut r, with(false));
        assert_eq!(r["findings"].as_array().unwrap().len(), 3, "without TapKVM's jail it stays open");
        assert_eq!(parse_lynis_report(text, with(true))["suggestions"], 2);
        assert_eq!(parse_lynis_report(text, with(false))["suggestions"], 3);
    }

    #[test]
    fn lynis_report_summary() {
        let r = parse_lynis_report(
            "report_datetime_end=2026-12-10 20:00:00\nhardening_index=63\nwarning[]=SSH-7408|Insecure SSH setting|-|-|\nsuggestion[]=BOOT-5122|x|-|-|\nsuggestion[]=AUTH-9230|y|-|-|\n",
            |_| false,
        );
        assert_eq!(r["hardening_index"], 63);
        assert_eq!(r["warnings"][0]["id"], "SSH-7408");
        assert_eq!(r["suggestions"], 2);
    }
}

#[cfg(test)]
mod default_password_tests {
    use super::*;

    /// 1.2.0 audit: an old DES hash (13 characters, no `$`) is checked too;
    /// it is the weakest kind, not one to skip.
    #[test]
    fn des_hashes_are_checked_too() {
        let (_, with) = shadow_accounts("old:abJnggxhB/yWI:19000::::::\nlocked:!abJnggxhB/yWI:19000::::::\n");
        assert_eq!(with, [("old".to_string(), "abJnggxhB/yWI".to_string())]);
    }

    /// 1.2.0 audit: a `NOPASSWD` rule for a `User_Alias` or a list of users
    /// counts for each user it names, also when the alias is in another file.
    #[test]
    fn nopasswd_through_user_aliases_and_lists() {
        let main = "User_Alias ADMINS = alice, %wheel, \\\n  dave\nUser_Alias OPS = erin : NET = frank\n";
        let d = "ADMINS ALL=(ALL) NOPASSWD: ALL\nbob,carol ALL=(ALL) NOPASSWD: ALL\nNET ALL=(ALL) NOPASSWD: /sbin/ip\nOPS ALL=(ALL) ALL\n";
        let r = nopasswd_rules_in(&[("/etc/sudoers".into(), main.into()), ("/etc/sudoers.d/x".into(), d.into())]);
        for u in ["alice", "bob", "carol", "dave", "frank"] {
            assert!(has_nopasswd(&r, u, &[]), "{u} has no NOPASSWD rule");
        }
        assert!(has_nopasswd(&r, "gina", &["wheel".into()]), "a group in an alias");
        assert!(!has_nopasswd(&r, "erin", &[]), "OPS has no NOPASSWD rule");
        assert!(!has_nopasswd(&r, "zed", &["sudo".into()]));
        // The single-file form sees aliases in its own text.
        let one = nopasswd_rules(&format!("{main}{d}"), "f");
        assert!(has_nopasswd(&one, "alice", &[]) && has_nopasswd(&one, "carol", &[]));
    }

    /// Re-audit: a backslash at the end of a comment continues nothing (sudo
    /// reads the next line as a rule), a trailing comment that names an alias
    /// hides no rule, and `#1000` is a user id, not a comment.
    #[test]
    fn sudoers_comments_hide_no_rule() {
        let who = |t: &str| nopasswd_rules(t, "f").into_iter().map(|r| r.who).collect::<Vec<_>>();
        assert_eq!(who("# old rules \\\nalice ALL=(ALL) NOPASSWD: ALL\n"), ["alice"], "a comment line does not continue");
        assert_eq!(who("Defaults lecture # see \\\nalice ALL=(ALL) NOPASSWD: ALL\n"), ["alice"], "nor a comment after a setting");
        assert_eq!(who("bob ALL=(ALL) NOPASSWD: ALL # was in User_Alias ADMINS\n"), ["bob"], "an alias named in a comment");
        assert_eq!(who("User_Alias A = x\nCmnd_Alias C = /bin/a, \\\n /bin/b\nA ALL=NOPASSWD: C\n"), ["A"], "alias lines are no rules");
        assert_eq!(who("#1000 ALL=(ALL) NOPASSWD: ALL\n"), ["#1000"], "a user id");
        assert_eq!(who("%#27 ALL=(ALL) NOPASSWD: ALL\n"), ["%#27"], "a group id");
        assert_eq!(who("#includedir /etc/NOPASSWD.d \\\ncarol ALL=(ALL) NOPASSWD: ALL\n"), ["carol"], "an include ends with its line");
        assert_eq!(who("#include /etc/NOPASSWD\n@includedir /etc/NOPASSWD.d\n"), Vec::<String>::new());
        assert_eq!(who("dave ALL=(ALL) ALL # NOPASSWD: later\n"), Vec::<String>::new(), "only a comment says NOPASSWD");
        assert_eq!(who("erin ALL=(ALL) \\  \n NOPASSWD: ALL\n"), ["erin"], "blanks after the backslash");
        assert_eq!(who("frank ALL=(ALL) NOPASSWD: /bin/x \\#1 \\\n , /bin/y\ngina ALL=NOPASSWD: ALL\n"), ["frank", "gina"], "an escaped #");
        let (users, groups) = ("root:x:0:0::/:/bin/sh\nivy:x:1000:1000::/:/bin/sh\n", "root:x:0:\nops:x:27:\n");
        assert_eq!(["#1000", "%#27", "#9", "joe"].map(|m| name_of_id(m, users, groups)), ["ivy", "%ops", "#9", "joe"]);
        let r = nopasswd_rules("User_Alias OPS = hana # and \\\nOPS ALL=NOPASSWD: ALL\n", "f");
        assert!(has_nopasswd(&r, "hana", &[]), "the alias has no comment in it");
    }

    #[test]
    fn shadow_is_read_without_locked_accounts() {
        let shadow = "root:!:19000:0:99999:7:::\ndaemon:*:19000::::::\npi:$y$j9T$abc$def:19000::::::\nguest::19000::::::\nsvc:!$6$x$y:19000::::::\n# c\nbroken\n";
        let (empty, with) = shadow_accounts(shadow);
        assert_eq!(empty, ["guest"]);
        assert_eq!(with, [("pi".to_string(), "$y$j9T$abc$def".to_string())]);
    }

    /// With the system's real `crypt`: an account whose password is on the list,
    /// one whose password is its own name, and one with a good password.
    #[tokio::test]
    async fn well_known_passwords_are_found_by_the_system_crypt() {
        crate::testtmp::need_tool("perl");
        let hash = |pw: &str| {
            let out = std::process::Command::new("perl").args(["-e", "print crypt($ARGV[0], q($6$testsalt$))", pw]).output().ok()?;
            let h = String::from_utf8(out.stdout).ok()?;
            h.starts_with("$6$").then_some(h)
        };
        let (Some(a), Some(b), Some(c)) = (hash("raspberry"), hash("alice"), hash("a-long-unlisted-passphrase")) else {
            panic!("perl's crypt() can't make SHA-512 hashes here");
        };
        let accounts = [("pi".to_string(), a), ("alice".to_string(), b), ("carol".to_string(), c)];
        assert_eq!(weak_accounts(&accounts, WELL_KNOWN_PASSWORDS).await.unwrap(), ["pi", "alice"]);
        assert_eq!(weak_accounts(&[], WELL_KNOWN_PASSWORDS).await.unwrap(), Vec::<String>::new());
    }
}

#[cfg(test)]
mod package_tests {
    use super::*;

    #[test]
    fn each_package_manager_has_its_install_command() {
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(
            install_command("apt", &["nftables"]),
            Some(("apt-get", s(&["-y", "-q", "-o", "DPkg::Lock::Timeout=300", "install", "nftables"])))
        );
        // D119: removal names only the given packages (no autoremove).
        assert_eq!(
            remove_command("apt", &["fail2ban"]),
            Some(("apt-get", s(&["-y", "-q", "-o", "DPkg::Lock::Timeout=300", "purge", "fail2ban"])))
        );
        assert_eq!(remove_command("pacman", &["x"]), Some(("pacman", s(&["-R", "--noconfirm", "x"]))));
        assert_eq!(remove_command("apk", &["x"]), None);
        assert!(QUIET_PKG_ENV.contains(&("NEEDRESTART_MODE", "l")) && QUIET_PKG_ENV.contains(&("APT_LISTBUGS_FRONTEND", "none")));
        // dnf, or yum where only that exists (this machine decides which).
        assert_eq!(install_command("dnf", &["a", "b"]), Some((crate::modules::dnf_program(), s(&["-y", "install", "a", "b"]))));
        assert_eq!(install_command("pacman", &["lynis"]), Some(("pacman", s(&["-S", "--needed", "--noconfirm", "lynis"]))));
        assert_eq!(install_command("apk", &["x"]), None);
    }

    #[tokio::test]
    async fn only_package_names_are_installed() {
        assert!(install_packages(&["--allow-untrusted"]).await.is_err());
        assert!(install_packages(&["a; rm -rf /"]).await.is_err());
    }
}

#[cfg(test)]
mod g18_tests {
    use super::*;

    #[test]
    fn sudo_stays_usable_after_the_fix() {
        assert!(sudo_off_refusal(false).is_some(), "no password: sudo would be lost");
        assert!(sudo_off_refusal(true).is_none());
    }

    #[test]
    fn locking_never_takes_the_last_way_in() {
        assert!(lock_refusal(1000, 0, false, false).is_some(), "password is the only way in");
        assert!(lock_refusal(1000, 2, true, false).is_some(), "sudo asks for that password");
        assert!(lock_refusal(1000, 2, true, true).is_none(), "key login and passwordless sudo stay");
        assert!(lock_refusal(1000, 1, false, false).is_none());
        assert!(lock_refusal(0, 1, true, false).is_none(), "root's password isn't what sudo asks for");
        assert!(lock_refusal(0, 0, true, false).is_some(), "root without a key keeps its password");
    }
}

#[cfg(test)]
mod port3_tests {
    use super::*;

    #[test]
    fn sudo_rights_come_from_sudo_itself() {
        assert_eq!(parse_sudo_list("User alice may run the following commands on box:\n    (ALL : ALL) ALL\n", ""), Some(true));
        assert_eq!(parse_sudo_list("", "User bob is not allowed to run sudo on box.\n"), Some(false));
        assert_eq!(parse_sudo_list("", "sudo: command not found"), None, "unknown: the page falls back to the group");
        let r = sudoers_text("alice", false);
        assert!(r.lines().any(|l| l == "alice ALL=(ALL:ALL) ALL") && !r.contains("NOPASSWD"), "with a password");
        assert!(!own_sudoers_file("alice").file_name().unwrap().to_string_lossy().contains(['.', '~']), "sudo skips names with . or ~");
    }

    /// D111: the passwordless rule must be the one sudo uses. sudo reads
    /// sudoers.d in byte order and the last match wins, so TapKVM's file must
    /// sort after every name it competes with.
    #[test]
    fn tapkvm_rule_is_read_after_every_other_drop_in() {
        let ours = own_sudoers_file("rpi").file_name().unwrap().to_string_lossy().into_owned();
        let mut names = vec![
            "010_pi-nopasswd".to_string(), // Raspberry Pi Imager
            "90-cloud-init-users".into(),  // cloud images
            "README".into(),
            "wheel".into(),
            "tapkvm-sudo-rpi".into(), // earlier TapKVM names
            "tapkvm-nopasswd-rpi".into(),
            "z-local".into(),
            ours.clone(),
        ];
        names.sort(); // sudo's order: plain byte order
        assert_eq!(names.last(), Some(&ours), "{names:?}");
        // The old pair was the bug: "sudo" sorted after "nopasswd" and won.
        assert!("tapkvm-sudo-rpi" > "tapkvm-nopasswd-rpi");
        assert!(old_sudoers_files("rpi").iter().all(|p| *p.file_name().unwrap().to_string_lossy() < *ours.as_str()));
    }

    #[test]
    fn one_rule_per_account_and_no_root_password_prompt() {
        for nopasswd in [false, true] {
            let t = sudoers_text("bob", nopasswd);
            let rules: Vec<&str> = t.lines().filter(|l| l.starts_with("bob ")).collect();
            assert_eq!(rules.len(), 1, "exactly one rule, so nothing in the file can override it: {t}");
            assert_eq!(rules[0], if nopasswd { "bob ALL=(ALL:ALL) NOPASSWD: ALL" } else { "bob ALL=(ALL:ALL) ALL" });
            // A global Defaults targetpw would ask for root's password.
            assert!(t.lines().any(|l| l == "Defaults:bob !targetpw, !rootpw"), "{t}");
        }
    }

    #[test]
    fn the_effective_check_reads_sudos_answer() {
        assert_eq!(parse_sudo_probe(true, ""), Some(true));
        assert_eq!(parse_sudo_probe(false, "sudo: a password is required\n"), Some(false));
        assert_eq!(parse_sudo_probe(false, "bob is not in the sudoers file.\n"), Some(false));
        assert_eq!(parse_sudo_probe(false, "Sorry, user bob is not allowed to execute '/usr/bin/true' as root on box.\n"), Some(false));
        assert_eq!(parse_sudo_probe(false, "sudo: sorry, you must have a tty to run sudo\n"), None, "unknown: fall back to the rules");
        assert_eq!(parse_sudo_probe(false, "runuser: user bob does not exist\n"), None);
    }
}

#[cfg(test)]
mod fix_tests {
    use super::*;
    use crate::netd_tools::host::script::{Script, get, machine, put};
    use crate::netd_tools::host::with;

    async fn until(what: &str, done: impl Fn() -> bool) {
        for _ in 0..500 {
            if done() {
                return;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("timed out waiting for {what}");
    }

    /// The rules of `user` that count, without comments.
    fn rules_of(text: &str, user: &str) -> Vec<String> {
        sudoers_lines(text).into_iter().filter(|l| l.split_whitespace().next() == Some(user)).collect()
    }

    /// An account whose only sudo rule is a NOPASSWD one keeps the same rights,
    /// now with a password: the Fix never takes sudo away.
    #[tokio::test]
    async fn turning_passwordless_sudo_off_keeps_the_rights_of_the_rule() {
        let s = Script::new().on("visudo", Ok("")).on("runuser -u jk", Err("sudo: a password is required"));
        let (fk, _, root) = machine("cmp-sudo-keep", s);
        put(&root, "/etc/passwd", "jk:x:1000:1000::/home/jk:/bin/bash\n");
        put(&root, "/etc/group", "sudo:x:27:\n");
        put(&root, "/etc/sudoers.d/jk", "jk ALL=(ALL) NOPASSWD: ALL\njk ALL=(www) SETENV:NOPASSWD : /bin/a, \\\n  /bin/b\n");
        with(fk.clone(), set_sudo_nopasswd("jk", false)).await.unwrap();
        let t = get(&root, "/etc/sudoers.d/jk");
        assert_eq!(rules_of(&t, "jk"), ["jk ALL=(ALL) PASSWD: ALL", "jk ALL=(www) SETENV:PASSWD : /bin/a, /bin/b"], "{t}");
        assert!(t.contains("Defaults:jk !targetpw, !rootpw"), "sudo asks for this account's own password: {t}");
        assert!(nopasswd_rules(&t, "f").is_empty(), "{t}");
        // A second run changes nothing.
        with(fk, set_sudo_nopasswd("jk", false)).await.unwrap();
        assert_eq!(get(&root, "/etc/sudoers.d/jk"), t);
    }

    #[test]
    fn only_the_tag_is_changed_in_a_rule() {
        assert_eq!(with_password("jk ALL=NOPASSWD: MY_NOPASSWD, /bin/x"), "jk ALL=PASSWD: MY_NOPASSWD, /bin/x");
        assert_eq!(with_password("jk ALL=(ALL) ALL, NOPASSWD:/sbin/reboot"), "jk ALL=(ALL) ALL, PASSWD:/sbin/reboot");
    }

    const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAABAgMEBQYHCAkKCwwNDg8QERITFBUWFxgZGhscHR4f k\n";

    /// Fix "root keys only" needs another way to root: a key for root, or an
    /// account with sudo that can sign in and use it.
    #[tokio::test]
    async fn root_keeps_its_password_while_it_is_the_only_way_in() {
        let run = async |name: &str, sshd: &str, shadow: &str, root_key: bool, pi_key: bool, pi_sudo: bool| {
            let answer = if pi_sudo {
                Ok("User pi may run the following commands on box:\n    (ALL : ALL) ALL\n")
            } else {
                Err("User pi is not allowed to run sudo on box.")
            };
            let s = Script::new().on("sshd -T", Ok(sshd)).on("sudo -n -l -U pi", answer);
            let (fk, _, root) = machine(name, s);
            let home = |u: &str| root.join("home").join(u);
            put(
                &root,
                "/etc/passwd",
                &format!("root:x:0:0::{}:/bin/bash\npi:x:1000:1000::{}:/bin/bash\n", home("root").display(), home("pi").display()),
            );
            put(&root, "/etc/shadow", shadow);
            for (u, on) in [("root", root_key), ("pi", pi_key)] {
                std::fs::create_dir_all(home(u)).unwrap();
                if on {
                    put(&root, &format!("/home/{u}/.ssh/authorized_keys"), KEY);
                }
            }
            with(fk, root_login_allowed(None, "prohibit-password")).await
        };
        let on = "permitrootlogin yes\npasswordauthentication yes\n";
        let keys = "permitrootlogin yes\npasswordauthentication no\n";
        let both = "root:$6$s$h:1::::::\npi:$6$s$h:1::::::\n";
        let locked = "root:$6$s$h:1::::::\npi:!:1::::::\n";
        let e = run("rk-none", on, locked, false, false, true).await.unwrap_err().to_string();
        assert!(e.contains("SSH key"), "{e}");
        assert!(run("rk-nosudo", on, both, false, true, false).await.is_err(), "no sudo: not a way to root");
        assert!(run("rk-nokey", keys, both, false, false, true).await.is_err(), "password sign-in is off for pi too");
        assert!(run("rk-nopw", on, locked, false, true, true).await.is_err(), "sudo asks for a password pi does not have");
        run("rk-key", on, locked, true, false, false).await.unwrap();
        run("rk-pi", on, both, false, false, true).await.unwrap();
        run("rk-pikey", keys, both, false, true, true).await.unwrap();
        run("rk-already", "permitrootlogin without-password\n", locked, false, false, false).await.unwrap();
    }

    /// A scan that fails says so: the reason is kept like that of any other fix.
    #[tokio::test]
    async fn a_failed_scan_leaves_its_reason() {
        let s = Script::new().on("dpkg-query", Ok("install ok installed")).on("nice", Err("lynis timed out"));
        let (fk, _, root) = machine("cmp-lynis-fail", s);
        let r = with(fk.clone(), async {
            start_lynis().await.unwrap();
            until("the scan", || !root.join("run/tapkvm-netd/lynis.running").exists()).await;
            fix_results()
        })
        .await;
        assert_eq!((r["lynis_scan"]["ok"].clone(), r["lynis_scan"]["error"].clone()), (json!(false), json!("lynis timed out")));
        // The scan ran, but its report is not there.
        let s = Script::new().on("dpkg-query", Ok("install ok installed")).on("nice", Ok(""));
        let (fk, _, root) = machine("cmp-lynis-noreport", s);
        let r = with(fk, async {
            start_lynis().await.unwrap();
            until("the scan", || !root.join("run/tapkvm-netd/lynis.running").exists()).await;
            fix_results()
        })
        .await;
        assert_eq!(r["lynis_scan"]["ok"], false, "{r}");
    }

    /// Deleting a scan also deletes Lynis's own copy of that report, and never
    /// one of another scan. The check then uses the newest kept report.
    #[tokio::test]
    async fn a_deleted_scan_is_gone_from_the_system_too() {
        let (fk, _, root) = machine("cmp-lynis-del", Script::new().on("dpkg-query", Ok("install ok installed")));
        put(&root, "/var/lib/tapkvm/lynis-reports/100.dat", "hardening_index=60\n");
        put(&root, "/var/lib/tapkvm/lynis-reports/200.dat", "hardening_index=65\n");
        put(&root, LYNIS_REPORT, "hardening_index=65\n");
        with(fk, async {
            lynis_delete(200).unwrap();
            assert!(!root.join("var/log/lynis-report.dat").exists());
            assert_eq!(probe().await.unwrap()["lynis"]["report"]["hardening_index"], 60, "the newest scan that is left");
            put(&root, LYNIS_REPORT, "hardening_index=70\n");
            lynis_delete(100).unwrap();
            assert_eq!(get(&root, LYNIS_REPORT), "hardening_index=70\n", "another scan's report stays");
            put(&root, "/var/lib/tapkvm/lynis-reports/300.dat", "hardening_index=70\n");
            lynis_delete(300).unwrap();
            let r = lynis_report(None).await.unwrap();
            assert_eq!((r["report"].clone(), r["raw"].clone()), (Value::Null, Value::Null));
        })
        .await;
    }
}

#[cfg(test)]
mod handled_kernel_tests {
    use super::*;

    /// Lynis takes the kernel of another board for a newer one (KRNL-5830).
    #[test]
    fn a_reboot_warning_counts_only_when_a_newer_kernel_waits() {
        let text = "warning[]=KRNL-5830|Reboot of system is most likely needed||text:reboot|\nwarning[]=X-1|other|-|-|\n";
        for (newest, left) in [(true, 1), (false, 2)] {
            let r = parse_lynis_report(text, |p| newest && p == NEWEST_KERNEL);
            assert_eq!(r["warnings"].as_array().unwrap().len(), left, "{newest}");
            let mut full = parse_lynis_full(text);
            mark_handled(&mut full, |p| newest && p == NEWEST_KERNEL);
            assert_eq!(full["handled"].as_array().unwrap().len(), 2 - left);
        }
    }
}

#[cfg(test)]
mod way_in_tests {
    use super::*;
    use crate::netd_tools::host::script::{Script, machine, put};
    use crate::netd_tools::host::with;

    #[test]
    fn only_a_rule_for_all_commands_as_root_gives_root() {
        let list = |rules: &str| {
            format!("Matching Defaults entries for pi on box:\n    env_reset\n\nUser pi may run the following commands on box:\n{rules}")
        };
        for yes in [
            "    (ALL : ALL) ALL\n",
            "    (ALL) NOPASSWD: ALL\n",
            "    (root) SETENV: NOPASSWD: ALL\n",
            "    (ALL) /bin/ls\n    (ALL) PASSWD: /bin/a, NOPASSWD: ALL\n",
        ] {
            assert!(sudo_gives_root(&list(yes)), "{yes}");
        }
        for no in ["    (ALL) /sbin/reboot\n", "    (www-data) ALL\n", "    (ALL) NOPASSWD: /opt/ALL\n", "    (ALL, !root) ALL\n", ""] {
            assert!(!sudo_gives_root(&list(no)), "{no}");
        }
        assert!(!sudo_gives_root("(ALL) ALL"), "no list");
    }

    /// "no" also stops the key of root, so only another account counts.
    #[tokio::test]
    async fn root_login_off_needs_another_account_with_sudo() {
        const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIAABAgMEBQYHCAkKCwwNDg8QERITFBUWFxgZGhscHR4f k\n";
        let run = async |name: &str, now: &str, rules: &str| {
            let list = format!("User pi may run the following commands on box:\n{rules}");
            let s = Script::new().on("sshd -T", Ok(now)).on("sudo -n -l -U pi", Ok(list.as_str()));
            let (fk, _, root) = machine(name, s);
            let home = |u: &str| root.join("home").join(u);
            let pw = format!("root:x:0:0::{}:/bin/bash\npi:x:1000:1000::{}:/bin/bash\n", home("root").display(), home("pi").display());
            put(&root, "/etc/passwd", &pw);
            put(&root, "/etc/shadow", "root:$6$s$h:1::::::\npi:$6$s$h:1::::::\n");
            std::fs::create_dir_all(home("pi")).unwrap();
            put(&root, "/home/root/.ssh/authorized_keys", KEY);
            with(fk, root_login_allowed(None, "no")).await
        };
        let keys = "permitrootlogin without-password\npasswordauthentication yes\n";
        assert!(run("off-reboot", keys, "    (ALL) /sbin/reboot\n").await.is_err(), "the key of root does not help");
        run("off-sudo", keys, "    (ALL : ALL) ALL\n").await.unwrap();
        run("off-already", "permitrootlogin no\n", "").await.unwrap();
    }
}
