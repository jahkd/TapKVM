//! Permissions and permission groups (D49).
//!
//! Owner: "users should have granular permissions but also have relevant
//! permission groups to apply so it doesn't become hard for admin to select all
//! features etc for that user."
//!
//! Model:
//! - A fixed catalogue of [`Perm`]s, each guarding one area of the API/GUI.
//! - **Groups** bundle permissions. Eight built-in groups (D49, D60, D65) can't be
//!   edited or deleted; admins can add their own (`groups` table). Built-ins
//!   are defined here and re-synced into every database at start-up, so new
//!   defaults reach existing installs too.
//! - **Separation of duties (SOC 2, D60):** only Administrator both manages
//!   users and changes security or system settings; the Auditor only reads;
//!   nobody can grant a permission they don't hold (`api::within`).
//! - **Keeping it current:** every permission must be placed deliberately:
//!   in at least one non-administrator group, or in [`ADMIN_ONLY`]. The tests
//!   below fail when a new permission is added without that decision, and pin
//!   each built-in group's exact contents so any change is reviewed.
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
    /// Virtual media (D74): insert, eject, upload and delete disk images.
    KvmMedia,
    /// Connect with a Remote Desktop app (D65).
    RdpConnect,
    /// Connect with a VNC app (D128).
    VncConnect,
    InputControl,
    /// Power control (D75): wake the source, press its power and reset buttons.
    PowerControl,
    /// Serial console of the source (D76).
    ConsoleUse,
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
    /// Web terminal: a shell on the device (D66).
    TerminalUse,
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
    pub const ALL: [Perm; 27] = [
        Perm::StreamView,
        Perm::PreviewView,
        Perm::DashboardView,
        Perm::KvmControl,
        Perm::KvmMedia,
        Perm::RdpConnect,
        Perm::VncConnect,
        Perm::InputControl,
        Perm::PowerControl,
        Perm::ConsoleUse,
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
        Perm::TerminalUse,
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
            Perm::KvmMedia => {
                ("kvm.media", "Control", "Virtual media: show disk images to the source as a USB drive (it can boot from them)", false)
            }
            Perm::RdpConnect => {
                ("rdp.connect", "Control", "Connect with a Remote Desktop app (watch; control too with kvm.control)", false)
            }
            Perm::VncConnect => ("vnc.connect", "Control", "Connect with a VNC app (watch; control too with kvm.control)", false),
            Perm::InputControl => ("input.control", "Control", "Rescan or restart the HDMI input", false),
            Perm::ConsoleUse => ("console.use", "Control", "Serial console of the source (its text console: boot messages, login)", true),
            Perm::PowerControl => ("power.control", "Control", "Power: wake the source and press its power and reset buttons", false),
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
            Perm::SecurityManage => (
                "security.manage",
                "Settings",
                "Certificates and encryption, remote control, Remote Desktop, web terminal on/off, Home Assistant logins, metrics token",
                true,
            ),
            Perm::SystemManage => ("system.manage", "System", "Reboot, restart, update, backup and restore", true),
            Perm::FilesRead => ("files.read", "System", "Browse and download files on the device", true),
            Perm::FilesWrite => ("files.write", "System", "Upload, rename and delete files on the device", true),
            Perm::SshManage => ("ssh.manage", "System", "SSH keys, SSH settings and Linux accounts", true),
            Perm::TerminalUse => ("terminal.use", "System", "Web terminal: a shell on the device (root-equivalent)", true),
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
    description: "Watch, use the live preview, take remote control (also over Remote Desktop), power the source on and off, manage recordings and the HDMI input, read the log.",
};
pub const AUDITOR: Builtin = Builtin {
    id: 3,
    name: "Auditor",
    description: "Read-only: dashboard, users, settings, event log, audit trail, security checks. Changes nothing.",
};
pub const ADMINISTRATOR: Builtin = Builtin { id: 4, name: "Administrator", description: "Everything." };
pub const SECURITY_OFFICER: Builtin = Builtin {
    id: 5,
    name: "Security officer",
    description: "Security checks and fixes, certificates, encryption, sign-in rules; reads the audit trail and logs. Can't manage users or the system.",
};
pub const USER_MANAGER: Builtin = Builtin {
    id: 6,
    name: "User manager",
    description: "Add, change and remove watch-only users and their devices (onboarding). Can only grant what it holds itself.",
};
pub const SYSTEM_ADMIN: Builtin = Builtin {
    id: 7,
    name: "System administrator",
    description: "Network, settings, updates, backups, files and SSH. Can't manage users or read the audit trail. Files and SSH give root access to the device.",
};
pub const RDP_USER: Builtin = Builtin {
    id: 8,
    name: "Remote desktop user",
    description: "Watch and control the HDMI source from a Remote Desktop or VNC app only. Can't open the admin page.",
};
pub const BUILTINS: [Builtin; 8] = [VIEWER, OPERATOR, AUDITOR, ADMINISTRATOR, SECURITY_OFFICER, USER_MANAGER, SYSTEM_ADMIN, RDP_USER];

/// Permissions deliberately held only by Administrator (and custom groups an
/// administrator makes). Every other permission must be in at least one other
/// built-in group (test `every_permission_is_placed`).
#[cfg(test)]
pub const ADMIN_ONLY: [Perm; 0] = [];
/// Custom group ids start here.
pub const FIRST_CUSTOM_GROUP: i64 = 100;

pub fn builtin_perms(id: i64) -> PermSet {
    use Perm::*;
    match id {
        1 => [StreamView].into(),
        2 => [
            StreamView,
            PreviewView,
            DashboardView,
            KvmControl,
            RdpConnect,
            VncConnect,
            InputControl,
            PowerControl,
            RecordingManage,
            LogsView,
        ]
        .into(),
        3 => [DashboardView, UsersView, SettingsView, LogsView, AuditView, ComplianceView].into(),
        4 => Perm::ALL.into(),
        5 => [DashboardView, UsersView, SettingsView, SecurityManage, LogsView, AuditView, ComplianceView, ComplianceFix].into(),
        6 => [StreamView, DashboardView, UsersView, UsersManage, DevicesManage].into(),
        7 => [
            DashboardView,
            InputControl,
            PowerControl,
            ConsoleUse,
            KvmMedia,
            SettingsView,
            SettingsManage,
            NetworkManage,
            SystemManage,
            FilesRead,
            FilesWrite,
            SshManage,
            TerminalUse,
            LogsView,
        ]
        .into(),
        8 => [StreamView, KvmControl, RdpConnect, VncConnect].into(),
        _ => PermSet::new(),
    }
}

/// May this user sign in to the admin web page? Any permission beyond watching
/// in the apps and Remote Desktop (D65: RDP-only accounts get no admin page;
/// remote control alone is only usable there or in the apps).
pub fn web_access(p: &PermSet) -> bool {
    p.iter().any(|x| !matches!(x, Perm::StreamView | Perm::RdpConnect | Perm::VncConnect | Perm::KvmControl))
}

/// Can this account make serious changes, i.e. does it hold a permission
/// that needs elevation (D30)? These must use an authenticator when
/// `auth.require_totp` is on (D135).
pub fn admin_capable(p: &PermSet) -> bool {
    p.iter().any(|x| x.needs_elevation())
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

    /// Each built-in group's exact contents: a change here must be deliberate
    /// (and reflected in docs/USER-GUIDE.md and DECISIONS.md D60).
    #[test]
    fn builtin_group_contents_are_pinned() {
        let k = |id| keys(&builtin_perms(id)).join(",");
        assert_eq!(k(VIEWER.id), "stream.view");
        assert_eq!(
            k(OPERATOR.id),
            "stream.view,preview.view,dashboard.view,kvm.control,rdp.connect,vnc.connect,input.control,power.control,recording.manage,logs.view"
        );
        assert_eq!(k(RDP_USER.id), "stream.view,kvm.control,rdp.connect,vnc.connect");
        // D65: an RDP-only account gets no admin page.
        assert!(!web_access(&builtin_perms(RDP_USER.id)));
        assert_eq!(k(AUDITOR.id), "dashboard.view,users.view,settings.view,logs.view,audit.view,compliance.view");
        assert_eq!(
            k(SECURITY_OFFICER.id),
            "dashboard.view,users.view,settings.view,security.manage,logs.view,audit.view,compliance.view,compliance.fix"
        );
        assert_eq!(k(USER_MANAGER.id), "stream.view,dashboard.view,users.view,users.manage,devices.manage");
        assert_eq!(
            k(SYSTEM_ADMIN.id),
            "dashboard.view,kvm.media,input.control,power.control,console.use,settings.view,settings.manage,network.manage,system.manage,files.read,files.write,ssh.manage,terminal.use,logs.view"
        );
        assert_eq!(BUILTINS.len(), 8);
        let ids: std::collections::HashSet<i64> = BUILTINS.iter().map(|b| b.id).collect();
        assert_eq!(ids.len(), BUILTINS.len(), "unique ids");
        assert!(BUILTINS.iter().all(|b| b.id < FIRST_CUSTOM_GROUP && !b.description.is_empty()));
    }

    /// A new permission must be placed deliberately: in a non-administrator
    /// built-in group, or listed in ADMIN_ONLY.
    #[test]
    fn every_permission_is_placed() {
        for p in Perm::ALL {
            let in_group = BUILTINS.iter().filter(|b| b.id != ADMINISTRATOR.id).any(|b| builtin_perms(b.id).contains(&p));
            assert!(in_group || ADMIN_ONLY.contains(&p), "{}: add it to a built-in group or to ADMIN_ONLY", p.key());
            let i = p.info();
            assert!(!i.label.is_empty() && !i.category.is_empty(), "{}: label and category", p.key());
        }
    }

    /// SOC 2 separation of duties for the built-in groups.
    #[test]
    fn separation_of_duties() {
        use Perm::*;
        for b in BUILTINS.iter().filter(|b| b.id != ADMINISTRATOR.id) {
            let p = builtin_perms(b.id);
            let users = p.contains(&UsersManage);
            let powerful =
                [SecurityManage, SystemManage, NetworkManage, FilesWrite, SshManage, ComplianceFix].iter().any(|x| p.contains(x));
            assert!(!(users && powerful), "{}: manages users and security/system", b.name);
            // Whoever runs the system doesn't also read (and so can't quietly review) the audit trail.
            assert!(!(p.contains(&SystemManage) && p.contains(&AuditView)), "{}: system + audit", b.name);
            // Auditors read only.
            if b.id == AUDITOR.id {
                assert!(p.iter().all(|x| x.key().ends_with(".view")), "{}", b.name);
            }
        }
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
