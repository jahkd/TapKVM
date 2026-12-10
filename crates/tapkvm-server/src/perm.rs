//! Permissions and permission groups (D49).
//!
//! Owner: "users should have granular permissions but also have relevant
//! permission groups to apply so it doesn't become hard for admin to select all
//! features etc for that user."
//!
//! Model:
//! - A fixed catalogue of [`Perm`]s, each guarding one area of the API/GUI.
//! - **Groups** bundle permissions. Four built-in groups (Viewer, Operator,
//!   Auditor, Administrator) can't be edited or deleted; admins can add their
//!   own (`groups` table).
//! - A user's **effective permissions** = the union of their groups' plus any
//!   extra permissions granted to them directly (`user_perms`). There are no
//!   "deny" entries: to take something away, change the groups.
//! - Serious actions still need an **elevated** web session (D30) on top of the
//!   permission ([`Perm::needs_elevation`]).
//! - Safety: at least one enabled user must keep [`Perm::UsersManage`]
//!   (checked in `db`), so nobody can lock everyone out of user management.
//!
//! The legacy `role` column is kept in step for older tools: `admin` when the
//! user is in the Administrator group, else `viewer`.

use serde::Serialize;
use std::collections::BTreeSet;

/// Every permission. The string form (`key`) is what's stored and sent to the GUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Perm {
    // Watching
    StreamView,
    PreviewView,
    DashboardView,
    // Controlling the source
    KvmControl,
    InputControl,
    RecordingManage,
    // People and devices
    UsersView,
    UsersManage,
    DevicesManage,
    // Settings
    SettingsView,
    SettingsManage,
    NetworkManage,
    SecurityManage,
    // System
    SystemManage,
    FilesRead,
    FilesWrite,
    SshManage,
    // Oversight
    LogsView,
    AuditView,
    ComplianceView,
    ComplianceFix,
}

/// Catalogue row for the GUI and docs.
#[derive(Debug, Clone, Serialize)]
pub struct PermInfo {
    pub key: &'static str,
    pub category: &'static str,
    pub label: &'static str,
    pub elevation: bool,
}

impl Perm {
    pub const ALL: [Perm; 21] = [
        Perm::StreamView,
        Perm::PreviewView,
        Perm::DashboardView,
        Perm::KvmControl,
        Perm::InputControl,
        Perm::RecordingManage,
        Perm::UsersView,
        Perm::UsersManage,
        Perm::DevicesManage,
        Perm::SettingsView,
        Perm::SettingsManage,
        Perm::NetworkManage,
        Perm::SecurityManage,
        Perm::SystemManage,
        Perm::FilesRead,
        Perm::FilesWrite,
        Perm::SshManage,
        Perm::LogsView,
        Perm::AuditView,
        Perm::ComplianceView,
        Perm::ComplianceFix,
    ];

    pub fn key(self) -> &'static str {
        self.info().key
    }

    pub fn parse(s: &str) -> Option<Perm> {
        Perm::ALL.into_iter().find(|p| p.key() == s)
    }

    /// Serious actions: the permission alone isn't enough, the web session must
    /// also be elevated (password + authenticator again, D30).
    pub fn needs_elevation(self) -> bool {
        self.info().elevation
    }

    pub fn info(self) -> PermInfo {
        let (key, category, label, elevation) = match self {
            Perm::StreamView => ("stream.view", "Watching", "Watch the stream in the apps", false),
            Perm::PreviewView => ("preview.view", "Watching", "Live preview in the admin page", false),
            Perm::DashboardView => ("dashboard.view", "Watching", "Dashboard and device status", false),
            Perm::KvmControl => ("kvm.control", "Control", "Remote keyboard and mouse (take control)", false),
            Perm::InputControl => ("input.control", "Control", "Rescan or restart the HDMI input", false),
            Perm::RecordingManage => ("recording.manage", "Control", "Start, stop, download and delete recordings", false),
            Perm::UsersView => ("users.view", "People & devices", "See users, devices and who is watching", false),
            // Not elevated by itself: managing watch-only accounts (a TV) is
            // routine (D30). Anything touching admin-page access is elevated
            // in api.rs (`need_users`).
            Perm::UsersManage => ("users.manage", "People & devices", "Add, change and remove users and groups", false),
            Perm::DevicesManage => {
                ("devices.manage", "People & devices", "Pair, rename and revoke devices; end sessions; kick viewers", false)
            }
            Perm::SettingsView => ("settings.view", "Settings", "See settings", false),
            Perm::SettingsManage => ("settings.manage", "Settings", "Change quality, audio, HDMI mode, time, alerts, backups", false),
            Perm::NetworkManage => ("network.manage", "Settings", "Change Wi-Fi and the setup hotspot", true),
            Perm::SecurityManage => {
                ("security.manage", "Settings", "Certificates, remote control, Home Assistant logins, metrics token", true)
            }
            Perm::SystemManage => ("system.manage", "System", "Reboot, restart, update, backup and restore", true),
            Perm::FilesRead => ("files.read", "System", "Browse and download files on the device", true),
            Perm::FilesWrite => ("files.write", "System", "Upload, rename and delete files on the device", true),
            Perm::SshManage => ("ssh.manage", "System", "SSH keys, SSH settings and Linux accounts", true),
            Perm::LogsView => ("logs.view", "Oversight", "Read the event log and diagnostics", false),
            Perm::AuditView => ("audit.view", "Oversight", "Read and download the audit trail", false),
            Perm::ComplianceView => ("compliance.view", "Oversight", "See security checks (compliance page)", false),
            Perm::ComplianceFix => ("compliance.fix", "Oversight", "Run security scans and apply fixes", true),
        };
        PermInfo { key, category, label, elevation }
    }
}

/// A set of permissions (ordered, so JSON output is stable).
pub type PermSet = BTreeSet<Perm>;

/// Parse a stored comma/space separated list, ignoring unknown keys (a newer
/// database read by an older binary).
pub fn parse_list(s: &str) -> PermSet {
    s.split([',', ' ']).filter_map(|k| Perm::parse(k.trim())).collect()
}

pub fn to_list(p: &PermSet) -> String {
    p.iter().map(|p| p.key()).collect::<Vec<_>>().join(",")
}

pub fn keys(p: &PermSet) -> Vec<&'static str> {
    p.iter().map(|p| p.key()).collect()
}

/// Built-in groups (ids are fixed; `db` creates them).
#[derive(Debug, Clone, Copy)]
pub struct Builtin {
    pub id: i64,
    pub name: &'static str,
    pub description: &'static str,
}

pub const VIEWER: Builtin = Builtin { id: 1, name: "Viewer", description: "Watch the stream in the apps. Can't open the admin page." };
pub const OPERATOR: Builtin = Builtin {
    id: 2,
    name: "Operator",
    description: "Watch, use the live preview, take remote control, manage recordings and the HDMI input, read the log.",
};
pub const AUDITOR: Builtin = Builtin {
    id: 3,
    name: "Auditor",
    description: "Read-only: dashboard, users, settings, event log, audit trail, security checks. Changes nothing.",
};
pub const ADMINISTRATOR: Builtin = Builtin { id: 4, name: "Administrator", description: "Everything." };
pub const BUILTINS: [Builtin; 4] = [VIEWER, OPERATOR, AUDITOR, ADMINISTRATOR];
/// Custom group ids start here.
pub const FIRST_CUSTOM_GROUP: i64 = 100;

pub fn builtin_perms(id: i64) -> PermSet {
    use Perm::*;
    match id {
        1 => [StreamView].into(),
        2 => [StreamView, PreviewView, DashboardView, KvmControl, InputControl, RecordingManage, LogsView].into(),
        3 => [DashboardView, UsersView, SettingsView, LogsView, AuditView, ComplianceView].into(),
        4 => Perm::ALL.into(),
        _ => PermSet::new(),
    }
}

/// May this user sign in to the admin web page? Any permission beyond watching
/// in the apps.
pub fn web_access(p: &PermSet) -> bool {
    p.iter().any(|x| *x != Perm::StreamView)
}

/// The legacy `role` value for a set of groups.
pub fn legacy_role(group_ids: &[i64]) -> &'static str {
    if group_ids.contains(&ADMINISTRATOR.id) { "admin" } else { "viewer" }
}

/// Catalogue for the GUI.
pub fn catalogue() -> Vec<PermInfo> {
    Perm::ALL.iter().map(|p| p.info()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip_and_are_unique() {
        let mut seen = std::collections::HashSet::new();
        for p in Perm::ALL {
            assert_eq!(Perm::parse(p.key()), Some(p));
            assert!(seen.insert(p.key()), "duplicate key {}", p.key());
            assert!(p.key().contains('.'));
        }
        assert_eq!(Perm::parse("nope"), None);
    }

    #[test]
    fn lists_parse_leniently() {
        let s = parse_list("stream.view, kvm.control future.thing,,");
        assert_eq!(keys(&s), vec!["stream.view", "kvm.control"]);
        assert_eq!(parse_list(&to_list(&s)), s);
    }

    #[test]
    fn builtin_groups() {
        assert_eq!(builtin_perms(ADMINISTRATOR.id).len(), Perm::ALL.len());
        assert!(!web_access(&builtin_perms(VIEWER.id)), "viewers use the apps only");
        for g in [OPERATOR, AUDITOR] {
            assert!(web_access(&builtin_perms(g.id)), "{} can sign in to the web page", g.name);
        }
        // The auditor changes nothing.
        let a = builtin_perms(AUDITOR.id);
        assert!(a.iter().all(|p| p.key().ends_with(".view")), "{:?}", keys(&a));
        // The operator can't touch users, settings or the system.
        let o = builtin_perms(OPERATOR.id);
        assert!(!o.contains(&Perm::UsersManage) && !o.contains(&Perm::SettingsManage) && !o.contains(&Perm::SystemManage));
        assert_eq!(legacy_role(&[OPERATOR.id, ADMINISTRATOR.id]), "admin");
        assert_eq!(legacy_role(&[OPERATOR.id]), "viewer");
    }

    #[test]
    fn serious_permissions_need_elevation() {
        for p in [Perm::NetworkManage, Perm::SystemManage, Perm::FilesRead, Perm::SshManage, Perm::ComplianceFix] {
            assert!(p.needs_elevation(), "{}", p.key());
        }
        for p in [Perm::StreamView, Perm::DashboardView, Perm::AuditView, Perm::UsersManage] {
            assert!(!p.needs_elevation(), "{}", p.key());
        }
    }
}
