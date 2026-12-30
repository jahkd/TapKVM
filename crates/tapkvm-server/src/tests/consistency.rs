//! Static consistency checks between code, GUI and docs. Cheap, and they catch
//! the drift that review misses: a GUI element id typo, an undocumented route,
//! a config key missing from the example file, a dangling D-number.

use std::collections::BTreeSet;

const INDEX_HTML: &str = include_str!("../../web/index.html");
const APP_JS: &str = include_str!("../../web/app.js");
const PREVIEW_JS: &str = include_str!("../../web/preview.js");
const SETUP_HTML: &str = include_str!("../../web/setup.html");
const SETUP_JS: &str = include_str!("../../web/setup.js");
const UI_JS: &str = include_str!("../../web/ui.js");
const API_RS: &str = concat!(
    include_str!("../api/mod.rs"),
    include_str!("../api/public.rs"),
    include_str!("../api/sessions.rs"),
    include_str!("../api/status.rs"),
    include_str!("../api/users.rs"),
    include_str!("../api/logs.rs"),
    include_str!("../api/settings.rs"),
    include_str!("../api/hardware.rs"),
    include_str!("../api/compliance.rs"),
    include_str!("../api/system.rs"),
    include_str!("../api/firewall.rs"),
    include_str!("../api/update.rs"),
    include_str!("../api/ops.rs"),
);
const PORTAL_RS: &str = include_str!("../portal.rs");
const PROTOCOL_MD: &str = include_str!("../../../../docs/PROTOCOL.md");
const DECISIONS_MD: &str = include_str!("../../../../docs/DECISIONS.md");
const EXAMPLE_TOML: &str = include_str!("../../../../deploy/config.example.toml");

/// `id="x"` / `id='x'` occurrences (HTML, and HTML built inside JS strings).
fn ids_defined(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for q in ["id=\"", "id='", "id=\\\""] {
        for part in text.split(q).skip(1) {
            let id: String = part.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
            if !id.is_empty() {
                out.insert(id);
            }
        }
    }
    out
}

/// Ids used as `$("#x…")`, `on("#x…")`, `$$("#x…")` in JS.
fn ids_used(js: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for pre in ["$(\"#", "$$(\"#", "on(\"#", "querySelector(\"#", "getElementById(\""] {
        for part in js.split(pre).skip(1) {
            let id: String = part.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect();
            if !id.is_empty() {
                out.insert(id);
            }
        }
    }
    out
}

#[test]
fn every_gui_element_the_js_uses_exists() {
    let mut defined = ids_defined(INDEX_HTML);
    defined.extend(ids_defined(APP_JS));
    defined.extend(ids_defined(PREVIEW_JS));
    defined.extend(ids_defined(UI_JS));
    let mut used = ids_used(APP_JS);
    used.extend(ids_used(PREVIEW_JS));
    let missing: Vec<_> = used.difference(&defined).collect();
    assert!(missing.is_empty(), "index.html lacks ids used by app.js/preview.js: {missing:?}");

    let mut sdef = ids_defined(SETUP_HTML);
    sdef.extend(ids_defined(SETUP_JS));
    let missing: Vec<_> = ids_used(SETUP_JS).into_iter().filter(|i| !sdef.contains(i)).collect();
    assert!(missing.is_empty(), "setup.html lacks ids used by setup.js: {missing:?}");
}

#[test]
fn every_gui_id_is_unique() {
    let mut seen = BTreeSet::new();
    for part in INDEX_HTML.split("id=\"").skip(1) {
        let id: String = part.chars().take_while(|c| *c != '"').collect();
        assert!(seen.insert(id.clone()), "duplicate id in index.html: {id}");
    }
}

/// `.route("/path", …)` strings in a source file.
fn routes(src: &str) -> Vec<String> {
    src.split(".route(\"").skip(1).map(|p| p.chars().take_while(|c| *c != '"').collect()).collect()
}

#[test]
fn every_route_is_documented_in_protocol_md() {
    let mut missing = vec![];
    for r in routes(API_RS).into_iter().chain(routes(PORTAL_RS)) {
        let parts: Vec<&str> = r.split('/').filter(|p| !p.is_empty() && !p.starts_with('{')).collect();
        let (first, last) = (parts.iter().take(2).copied().collect::<Vec<_>>().join("/"), parts.last().copied().unwrap_or(""));
        let documented = PROTOCOL_MD.lines().any(|l| l.contains(&format!("/{first}")) && l.contains(last));
        if !documented {
            missing.push(r);
        }
    }
    assert!(missing.is_empty(), "routes not mentioned in docs/PROTOCOL.md: {missing:?}");
}

#[test]
fn every_decision_cited_in_code_exists() {
    // Every source file, wherever it lives (files move; a fixed list goes stale).
    fn collect(dir: &std::path::Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                if p.file_name().is_some_and(|n| n != "tests") {
                    collect(&p, out);
                }
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(std::fs::read_to_string(&p).unwrap());
            }
        }
    }
    let mut src = vec![];
    collect(std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/src")), &mut src);
    assert!(src.len() > 60, "found the source tree");
    let mut cited = BTreeSet::new();
    for s in &src {
        for (i, _) in s.match_indices('D') {
            let part = &s[i + 1..];
            let n: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
            // "D44", not the D in "0x0D80" or "HD30".
            let prev_ok = !s[..i].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric());
            if prev_ok && (1..=3).contains(&n.len()) && part[n.len()..].starts_with([')', ',', ' ', '.', ';', ':']) {
                cited.insert(n.parse::<u32>().unwrap());
            }
        }
    }
    let missing: Vec<_> = cited.iter().filter(|n| !DECISIONS_MD.contains(&format!("## D{n} "))).collect();
    assert!(missing.is_empty(), "decisions cited in code but missing from DECISIONS.md: {missing:?}");
}

#[test]
fn example_config_documents_every_key() {
    let def = toml::to_string(&crate::config::Config::default()).unwrap();
    let keys: Vec<&str> = def.lines().filter_map(|l| l.split_once(" = ").map(|(k, _)| k.trim())).collect();
    let missing: Vec<_> = keys.iter().filter(|k| !EXAMPLE_TOML.contains(&format!("{k} ="))).collect();
    assert!(missing.is_empty(), "deploy/config.example.toml lacks keys: {missing:?}");
}

/// Every server ↔ netd message survives a JSON round trip, and the `cmd`
/// names are unique (a typo would silently route to the wrong handler).
#[test]
fn netd_protocol_round_trips() {
    use crate::netctl::NetdRequest as N;
    let all = vec![
        N::Status,
        N::Scan,
        N::Connect { ssid: "a\"b".into(), password: Some("p w".into()), hidden: true },
        N::SetHotspot { password: Some("new pass".into()), ssid: None, reset_ssid: true },
        N::Forget { ssid: "x".into() },
        N::SetClock { unix_ms: 1_800_000_000_123, source: "https (2 sources)".into() },
        N::NtpRefresh { extra: vec!["ntp.lan".into()], sync: true },
        N::HidGadget {
            enable: true,
            mouse: "absolute".into(),
            speed: crate::netd_kvm::UsbSpeed::High,
            bus_powered: true,
            max_ma: 500,
            media: true,
        },
        N::MediaSet { image: Some("debian 13.iso".into()), cdrom: true, read_only: true },
        N::GpioPulse { chip: "gpiochip0".into(), line: 17, active_low: true, ms: 300 },
        N::GpioRead { chip: "gpiochip0".into(), line: 22, active_low: false, bias: "pull-down".into() },
        N::GpioList,
        N::FirewallApply {
            enabled: true,
            plan: crate::firewall::Plan {
                auto: vec![crate::firewall::Rule {
                    port: 443,
                    proto: "tcp".into(),
                    from: String::new(),
                    note: "Admin page and apps".into(),
                }],
                custom: vec![crate::firewall::Rule { port: 9000, proto: "udp".into(), from: "192.168.1.0/24".into(), note: "x".into() }],
                ..Default::default()
            },
            confirm_secs: 60,
        },
        N::FirewallConfirm,
        N::UsbList,
        N::LynisReport { id: None },
        N::LynisUpdate,
        N::HardeningReapply { ids: vec![] },
        N::HealthProbe,
        N::DiskReadTest { from: 0 },
        N::DeviceDigest,
        N::RtcWrite { device: "rtc0".into() },
        N::FirewallOthers { ports: vec![(443, "tcp".into())] },
        N::FirewallOthersOpen { ports: vec![] },
        N::LynisDelete { id: 1 },
        N::PackageUpdates { refresh: false },
        N::SystemUpdatesCheck,
        N::SystemUpdatesStart,
        N::SystemUpdatesStatus,
        N::SystemUpdatesLog { id: Some(1_767_000_000) },
        N::SecurityUpdatesStatus,
        N::RestartNeed,
        N::RebootDuringUpdates,
        N::UsbAdd { uuid: "ABCD-1234".into() },
        N::UsbRemove { id: "abcd1234".into() },
        N::StorageDir { path: "/mnt/tapkvmusb/abcd1234/tapkvm/backups".into() },
        N::FirewallStatus,
        N::SerialGrant { port: "/dev/ttyUSB0".into() },
        N::BackupToDir { db_snapshot: "/run/x.db".into(), dir: "/media/usb".into(), keep: 7, kind: "manual".into() },
        N::BackupFetch { dir: "/media/usb".into(), name: "tapkvm-backup-x-v1-1-manual.tapkvmbak".into() },
        N::BackupList { dir: "/media/usb".into() },
        N::BackupDelete { dir: "/media/usb".into(), name: "tapkvm-backup-x-v1-1-manual.tapkvmbak".into() },
        N::BackupRestoreFile { dir: "/media/usb".into(), name: "tapkvm-backup-x-v1-1-manual.tapkvmbak".into(), passphrase: None },
        N::BackupRecovery { passphrase: None },
        N::RestoreApply { token: "t".into(), identity: "keep".into() },
        N::Restore { size: 5, passphrase: None },
        N::BackupUpload { size: 5, dir: "/media/usb".into() },
        N::UpdateApply { size: 9, db_snapshot: "/run/tapkvm/update.db".into(), allow_downgrade: true },
        N::UpdateStatus,
        N::UpdatePackageRecord,
        N::UpdateRollback,
        N::Diagnostics { extra: None },
        N::Download { path: "/etc/hostname".into() },
        N::Upload { path: "/tmp/x".into(), size: 3, overwrite: false },
    ];
    let mut cmds = BTreeSet::new();
    for r in &all {
        let j = serde_json::to_string(r).unwrap();
        let back: N = serde_json::from_str(&j).unwrap();
        assert_eq!(format!("{back:?}"), format!("{r:?}"), "{j}");
        let v: serde_json::Value = serde_json::from_str(&j).unwrap();
        assert!(cmds.insert(v["cmd"].as_str().unwrap().to_string()), "duplicate cmd {j}");
    }
    assert!(serde_json::from_str::<N>(r#"{"cmd":"rm_rf"}"#).is_err(), "unknown commands are rejected");
}

/// D80: on the pages that have sub-pages, every card belongs to one, and
/// every sub-page in the sidebar has at least one card (a card without a
/// sub-page would show on all of them; a link without cards is an empty page).
#[test]
fn every_settings_and_system_card_is_on_a_sub_page() {
    for page in ["settings", "system"] {
        let start = INDEX_HTML.find(&format!("data-page=\"{page}\"")).unwrap_or_else(|| panic!("no page {page}"));
        let body = &INDEX_HTML[start..];
        let body = &body[..body[1..].find("<section data-page=").map(|i| i + 1).unwrap_or(body.len())];
        // Cards directly in the page's grid are indented by eight spaces.
        let cards: Vec<&str> = body.lines().filter(|l| l.starts_with("        <div ") && l.contains("class=\"card")).collect();
        assert!(cards.len() >= 10, "{page}: found only {} cards", cards.len());
        let sub_of = |l: &str| l.split("data-sub=\"").nth(1).and_then(|r| r.split('"').next()).map(str::to_string);
        let untagged: Vec<&&str> = cards.iter().filter(|l| sub_of(l).is_none()).collect();
        assert!(untagged.is_empty(), "{page}: cards without data-sub: {untagged:?}");
        let nav =
            INDEX_HTML.split(&format!("class=\"subnav\" data-for=\"{page}\">")).nth(1).unwrap_or_else(|| panic!("no subnav for {page}"));
        let nav = &nav[..nav.find("</div>").unwrap()];
        let links: std::collections::BTreeSet<String> =
            nav.split("data-sub=\"").skip(1).map(|r| r.split('"').next().unwrap().to_string()).collect();
        let used: std::collections::BTreeSet<String> = cards.iter().filter_map(|l| sub_of(l)).collect();
        assert_eq!(links, used, "{page}: sidebar sub-pages and the cards' data-sub values differ");
        for l in &links {
            assert!(nav.contains(&format!("href=\"#{page}/{l}\"")), "{page}/{l}: link target");
        }
    }
}

/// The service account has one name everywhere (D85): the server's constant,
/// the systemd unit, the installer and the udev rule for the USB gadget.
#[test]
fn the_service_account_has_one_name() {
    let name = crate::config::SERVICE_USER;
    let unit = include_str!("../../../../deploy/tapkvm-server.service");
    assert!(unit.contains(&format!("User={name}\nGroup={name}\n")), "deploy/tapkvm-server.service");
    let lib = include_str!("../../../../scripts/install/lib.sh");
    assert!(lib.contains(&format!("\nTAPKVM_USER={name}\n")), "scripts/install/lib.sh");
    let boot = include_str!("../../../../scripts/install/30-boot-config.sh");
    assert!(boot.contains(&format!("GROUP=\"{name}\"")), "udev rule in 30-boot-config.sh");
    // The installer never names the account literally outside lib.sh.
    for (file, text) in [
        ("60-files.sh", include_str!("../../../../scripts/install/60-files.sh")),
        ("70-init.sh", include_str!("../../../../scripts/install/70-init.sh")),
    ] {
        assert!(
            !text.contains("tapkvm:tapkvm") && !text.contains("-o tapkvm ") && !text.contains("--gid tapkvm "),
            "{file} still names the old account"
        );
    }
}

/// Every table the admin page fills shows a message when it has no rows,
/// instead of a bare header or nothing (see `syncEmpty` in app.js).
#[test]
fn every_filled_table_has_an_empty_message() {
    let mut missing = Vec::new();
    for tag in ["<table", "<tbody"] {
        for part in INDEX_HTML.split(tag).skip(1) {
            let open = &part[..part.find('>').unwrap_or(part.len())];
            if open.contains("id=\"") && !open.contains("data-empty=\"") {
                missing.push(format!("{tag}{open}>"));
            }
        }
    }
    assert!(missing.is_empty(), "tables without data-empty=\"…\": {missing:?}");
    assert!(APP_JS.contains("function syncEmpty("), "the empty-list helper is gone from app.js");
}

/// The admin page and the setup page never use the browser's own alert(),
/// confirm() or prompt(): questions go through the page's dialogs
/// (`confirmDialog`, `ask`) so they match the page and can't be suppressed.
#[test]
fn no_browser_dialogs_in_the_pages() {
    let files = [
        ("app.js", include_str!("../../web/app.js")),
        ("preview.js", include_str!("../../web/preview.js")),
        ("pure.js", include_str!("../../web/pure.js")),
        ("setup.js", include_str!("../../web/setup.js")),
        ("ui.js", UI_JS),
        ("index.html", INDEX_HTML),
        ("setup.html", include_str!("../../web/setup.html")),
    ];
    let mut found = Vec::new();
    for (name, text) in files {
        for (n, line) in text.lines().enumerate() {
            for word in ["alert(", "confirm(", "prompt("] {
                let mut from = 0;
                while let Some(i) = line[from..].find(word) {
                    let at = from + i;
                    let before = line[..at].chars().next_back();
                    // `confirmDialog(` and `x.alertSomething(` don't match; a bare
                    // call or `window.confirm(` does.
                    if before.is_none_or(|c| !(c.is_alphanumeric() || c == '_')) {
                        found.push(format!("{name}:{}: {}", n + 1, line.trim()));
                    }
                    from = at + word.len();
                }
            }
        }
    }
    assert!(found.is_empty(), "browser dialogs in the pages: {found:#?}");
    assert!(INDEX_HTML.contains("id=\"confirm\""), "the confirmation dialog is gone from index.html");
}

// ------------------------------------------- portal audit, part A (section 14)

/// GA7 (P-A1): the polls the page makes on its own say so, and the server
/// doesn't count them as activity (perms.rs checks that half).
#[test]
fn background_polls_say_so() {
    assert!(APP_JS.contains(r#"const BACKGROUND = { headers: { "X-TapKVM-Background": "1" } };"#));
    for f in ["refresh", "loadStats", "loadViewers", "loadConnected"] {
        let body = js_fn_body(APP_JS, f);
        assert!(body.contains("BACKGROUND)"), "{f} must send X-TapKVM-Background");
    }
    assert!(js_fn_body(APP_JS, "refresh").contains("document.hidden"), "a hidden tab doesn't poll");
    assert!(APP_JS.contains(r#"addEventListener("visibilitychange", () => { if (!document.hidden) refresh(); })"#));
}

/// 1.0.15: a browser or viewer that stops reading must not hold its task:
/// in the terminal a stuck send also kept the 5-second sign-out and idle
/// checks from running, so a root shell stayed open past them. Every
/// WebSocket send in these handlers goes through `ws_send` (time limit).
#[test]
fn websocket_sends_have_a_time_limit() {
    for (name, src) in [
        ("stream.rs", include_str!("../stream.rs")),
        ("terminal.rs", include_str!("../terminal.rs")),
        ("console.rs", include_str!("../console.rs")),
    ] {
        for (i, l) in src.lines().enumerate() {
            let code = l.split("//").next().unwrap();
            if code.contains("tx.send(") && !code.contains("SEND_LIMIT") {
                panic!("{name}:{}: a WebSocket send without a time limit (use crate::ws_send): {}", i + 1, l.trim());
            }
        }
    }
}

/// 1.0.15: Preview → Start waits for a stream token; if the page was left
/// meanwhile, the stream must not start on the hidden page (it held a
/// WebSocket, a decoder and a viewer place until Preview was opened again).
#[test]
fn preview_starts_only_while_preview_is_open() {
    let at = APP_JS.find(r##"on("#pv-start""##).expect("the Start handler");
    let h = &APP_JS[at..at + APP_JS[at..].find("}));").unwrap()];
    let token = h.find("stream-token").unwrap();
    let check = h.find(r#"state.tab !== "preview""#).expect("the handler checks the page is still Preview");
    assert!(token < check && check < h.find("tapkvmPreview.start").unwrap(), "checked after the token, before starting:\n{h}");
}

/// 1.0.15: Files: click folder A, then B; if A's list arrives last the page
/// must still show B (the newest click wins).
#[test]
fn the_newest_folder_click_wins() {
    let b = js_fn_body(APP_JS, "loadDir");
    let bump = b.find("++state.fmSeq").expect("loadDir numbers its request");
    let wait = b.find("await api(").unwrap();
    let drop = b.find("seq !== state.fmSeq").expect("an older answer is dropped");
    assert!(bump < wait && wait < drop && drop < b.find("state.fmPath = r.path").unwrap());
}

/// 1.0.15: a failed load marks the lists of the page it was started on,
/// not whichever page is open when the error arrives (open System, click
/// Settings: a slow System call failing used to write "Couldn't load this
/// list" into Settings and leave System on "Loading…").
#[test]
fn a_failed_load_marks_the_page_it_started_on() {
    let g = js_fn_body(APP_JS, "guard");
    let at = g.find("const tab = state.tab").expect("guard notes the page when the call starts");
    assert!(at < g.find("await").unwrap(), "the page is noted before the first await");
    assert!(g.contains("listsFailed(e.message, tab)"), "guard marks that page");
    let lf = js_fn_body(APP_JS, "listsFailed");
    assert!(!lf.contains("state.tab"), "listsFailed marks the page it is given");
}

/// GA6 (P-A2): signing out forgets the previous user's pages, so the next
/// sign-in loads every page again and shows nothing of theirs meanwhile.
#[test]
fn signing_out_resets_the_pages() {
    let body = js_fn_body(APP_JS, "showLogin");
    for want in [
        "state.routed = false",
        "resetPages()",
        "state.perms = []",
        "state.permCat = null",
        "state.connectedAt = 0",
        "state.statsAt = 0",
        "state.fmPath = \"/\"",
        "#dlg",
        "#confirm",
        // 1.0.15: follow-up polls and the last user's SSH keys card end too
        // (a poll after sign-out got a 401 and showed the sign-in again,
        // closing dialogs and moving focus while someone typed).
        "clearTimeout(bkPoll)",
        "clearTimeout(rtPoll)",
        "clearTimeout(toolsTimer)",
        "toolsTimer = null",
        "clearTimeout(state.afPoll)",
        "clearTimeout(state.haPoll)",
        "state.keysUser = null",
        "#keys-card",
    ] {
        assert!(body.contains(want), "showLogin must reset {want}");
    }
    let reset = js_fn_body(APP_JS, "resetPages");
    for want in ["loadingNotes()", "#d-banners", "dl.kv", "#pv-stats", "takeRecords()"] {
        assert!(reset.contains(want), "resetPages must clear {want}");
    }
    assert!(js_fn_body(APP_JS, "loadingNotes").contains("[data-empty]"), "every list goes back to Loading…");
    assert!(js_fn_body(APP_JS, "route").contains("routeLoads(state.tab, state.routed, tab, state.loadedWith, state.perms)"));
}

/// P-A3: the dashboard asks for the viewers list only with users.view (an
/// operator got a 403 toast every 2 s), and the card carries the mark.
#[test]
fn the_dashboard_asks_only_for_what_it_may_see() {
    let body = js_fn_body(APP_JS, "refresh");
    assert!(body.contains(r#"if (want.includes("viewers")) guard(loadViewers)();"#), "viewers only with users.view (pollsFor)");
    assert!(!body.contains("\n  loadViewers();"), "no unguarded viewers poll");
    assert!(INDEX_HTML.contains(r#"id="dw-viewers" data-perm="users.view""#));
    assert!(INDEX_HTML.contains(r##"href="#system/storage" data-perm="recording.manage""##));
    for f in ["loadViewers", "loadClients"] {
        assert!(js_fn_body(APP_JS, f).contains("markPerms("), "{f}: rows built after applyPerms are marked too");
    }
}

/// P-A4: the preview has one teardown, used when the socket closes and by
/// Stop, that lets go of everything control and playback hold.
#[test]
fn the_preview_tears_down_in_one_place() {
    let t = js_fn_body(PREVIEW_JS, "teardown");
    for want in ["clearInterval(statsTimer)", "previewIdle()", "kvmState(", "actx.close()", ".close()", "#pv-stats", "overlay("] {
        assert!(t.contains(want), "teardown must undo {want}");
    }
    assert!(js_fn_body(PREVIEW_JS, "stop").contains("teardown("), "Stop uses the teardown");
    let close = &PREVIEW_JS[PREVIEW_JS.find("ws.onclose").expect("ws.onclose")..];
    assert!(close[..close.find('\n').unwrap()].contains("teardown("), "a closed socket uses the teardown");
    assert!(js_fn_body(PREVIEW_JS, "keys").contains("shouldForwardKey("), "keys go to the source only while in control");
    // kvmState with the idle state hides the touch bar, resets the cursor and leaves pointer lock.
    let k = js_fn_body(PREVIEW_JS, "kvmState");
    for want in ["#kvm-touch", "style.cursor", "exitPointerLock", "sticky.clear()", "gamepadWatch()"] {
        assert!(k.contains(want), "kvmState: {want}");
    }
}

/// P-A5: the 2-second status poll never stacks requests behind a slow
/// answer, and an older answer never overwrites a newer one.
#[test]
fn status_polls_do_not_overlap() {
    let body = js_fn_body(APP_JS, "refresh");
    assert!(body.contains("fromTimer && statusPoll.inFlight"), "the timer skips while a poll is out");
    assert!(body.contains("acceptReply(statusPoll.shown, seq)"), "older answers are dropped");
    assert!(body.contains("finally"), "the in-flight count always goes down");
    assert!(APP_JS.contains("setInterval(() => { refresh(true);"), "the timer marks its calls");
}

/// P-A6: resetting a password, disabling, revoking and deleting on the
/// Clients page ask first in the page's dialog; the reset result says how
/// many admin-page sessions ended.
#[test]
fn clients_actions_that_lock_someone_out_ask_first() {
    for attr in ["data-reset", "data-toggle", "data-rev", "data-del"] {
        let at = APP_JS.find(&format!("$$(\"[{attr}]\"")).unwrap_or_else(|| panic!("{attr} handler"));
        let end = at + APP_JS[at..].find("})));").expect("handler end");
        assert!(APP_JS[at..end].contains("confirmDialog("), "{attr}: no confirmDialog before acting");
    }
    let at = APP_JS.find("$$(\"[data-reset]\"").unwrap();
    let h = &APP_JS[at..at + APP_JS[at..].find("})));").unwrap()];
    assert!(h.contains("r.ended_sessions"), "the reset result reports ended sessions");
    assert!(!APP_JS.contains("Existing app sessions keep working"), "old reset text");
}

/// P-A7: the setup page's Connect can't be sent twice, and after it the page
/// keeps asking for the status, so a failed join shows its error and the form
/// again (setup.html promises "this page will show the error").
#[test]
fn the_setup_page_follows_the_join() {
    let submit = &SETUP_JS[SETUP_JS.find("bindForm(\"#f\"").expect("submit handler")..];
    assert!(submit.contains("btn.disabled = true") && submit.contains("btn.disabled = false"), "Connect disabled while sending");
    assert!(submit.contains("followConnect("), "the result is followed");
    let f = js_fn_body(SETUP_JS, "followConnect");
    assert!(f.contains("/api/setup/status") && f.contains("5000"), "status every 5 s");
    assert!(f.contains("catch"), "a failed request (away from the hotspot) is not an error");
    assert!(f.contains("last_error") && f.contains("#f\").classList.remove(\"hidden\")"), "the error and the form come back");
    assert!(f.contains("clearTimeout(followTimer)"), "one follow-up at a time");
    assert!(SETUP_HTML.contains("This page then shows the error"));
}

/// P-A8: the recording button is disabled while its request runs, takes its
/// label from the answer (not the status from up to 2 s before), and the
/// status poll doesn't flip it back with an answer asked for earlier.
#[test]
fn the_recording_button_waits_for_its_answer() {
    let at = APP_JS.find("on(\"#rec-toggle\", \"click\"").expect("handler");
    let h = &APP_JS[at..at + APP_JS[at..].find("\n}));").unwrap()];
    assert!(h.contains("b.disabled = true") && h.contains("b.disabled = false"), "disabled while sending");
    assert!(h.contains("recToggleNext(") && h.contains("showRec(r.active)"), "label from the answer");
    assert!(!h.contains("state.status?.recording"), "not from the last status poll");
    let r = js_fn_body(APP_JS, "refresh");
    assert!(r.contains("seq > state.recAfter"), "an older status doesn't flip the button back");
}

/// P-A9: every "System → X" and "Settings → X" in the page and its scripts
/// names a sub-page that exists (the labels in index.html's sub-navigation).
#[test]
fn page_references_name_real_sub_pages() {
    let mut labels: Vec<(&str, String)> = vec![];
    for tab in ["system", "settings"] {
        let nav = &INDEX_HTML[INDEX_HTML.find(&format!("<div class=\"subnav\" data-for=\"{tab}\">")).unwrap()..];
        let nav = &nav[..nav.find("</div>").unwrap()];
        for part in nav.split("data-sub=").skip(1) {
            let text = &part[part.find('>').unwrap() + 1..];
            labels.push((tab, text[..text.find('<').unwrap()].replace("&amp;", "&")));
        }
    }
    assert!(labels.len() >= 10, "{labels:?}");
    let files =
        [("app.js", APP_JS), ("index.html", INDEX_HTML), ("preview.js", PREVIEW_JS), ("pure.js", include_str!("../../web/pure.js"))];
    let mut bad = vec![];
    for (name, src) in files {
        for (word, tab) in [("System → ", "system"), ("Settings → ", "settings")] {
            for (at, _) in src.match_indices(word) {
                let rest = src[at + word.len()..].replace("&amp;", "&");
                if !labels.iter().any(|(t, l)| *t == tab && rest.starts_with(l.as_str())) {
                    let line = src[..at].matches('\n').count() + 1;
                    bad.push(format!("{name}:{line}: {}", &src[at..(at + 40).min(src.len())]));
                }
            }
        }
    }
    assert!(bad.is_empty(), "references to sub-pages that don't exist:\n{}", bad.join("\n"));
}

/// P-A9: the dashboard's words follow the device: the detected disk, no
/// Wi-Fi line on a device without Wi-Fi, and the sign-in code box starts over.
#[test]
fn dashboard_words_follow_the_device() {
    assert!(!INDEX_HTML.contains("Save to SD card now") && !APP_JS.contains("flushes to SD\""), "hard-coded SD card");
    let r = js_fn_body(APP_JS, "refresh");
    assert!(r.contains("diskWords(s.disk_kind)"), "the detected disk");
    assert!(r.contains("w.wifi_present === false") && r.contains("No Wi-Fi on this device"));
    let at = APP_JS.find("bindForm(\"#login-form\"").unwrap();
    let h = &APP_JS[at..at + 600];
    assert!(h.contains("$(\"#lt\").placeholder = LT_PLACEHOLDER"), "the code box's hint starts over on each attempt");
}

/// P-A10: after picking Stretch/Fit/Fill the list lets go of the keyboard
/// (keys go to the source again, not to the list), and Snapshot waits for
/// the first decoded picture (before, it saved an empty canvas).
#[test]
fn preview_scale_and_snapshot_details() {
    for id in ["#pv-scale", "#fs-scale"] {
        let at = PREVIEW_JS.find(&format!("$(\"{id}\")?.addEventListener(\"change\"")).unwrap_or_else(|| panic!("{id} handler"));
        let line = &PREVIEW_JS[at..at + PREVIEW_JS[at..].find('\n').unwrap()];
        assert!(line.contains(".blur()"), "{id}: focus stays on the list");
    }
    let start = js_fn_body(PREVIEW_JS, "start");
    assert!(start.contains("$(\"#pv-snap\").disabled = true"), "Snapshot off until a picture arrives");
    assert!(!start.contains("$(\"#pv-snap\").disabled = false"));
    let video = js_fn_body(PREVIEW_JS, "setupVideo");
    assert!(video.contains("firstFrame()"), "the first decoded frame turns Snapshot on");
    assert!(js_fn_body(PREVIEW_JS, "firstFrame").contains("#pv-snap"));
}

/// GA3: the page keeps three intervals and no more, each cleared where it
/// stops (sign-out, preview teardown, gamepad gone), and the status timer
/// asks pure.js pollsFor() what to fetch.
#[test]
fn intervals_are_counted_and_stopped() {
    let setup = include_str!("../../web/setup.js");
    let pure = include_str!("../../web/pure.js");
    let expect = [("app.js", APP_JS, 1), ("preview.js", PREVIEW_JS, 2), ("setup.js", setup, 0), ("pure.js", pure, 0)];
    for (name, src, n) in expect {
        assert_eq!(src.matches("setInterval(").count(), n, "{name}: intervals beyond state.timer, statsTimer and gpTimer");
    }
    for (src, var, stop) in
        [(APP_JS, "state.timer", "showLogin"), (PREVIEW_JS, "statsTimer", "teardown"), (PREVIEW_JS, "gpTimer", "gamepadWatch")]
    {
        assert!(src.contains(&format!("{var} = setInterval(")), "{var}");
        assert!(js_fn_body(src, stop).contains(&format!("clearInterval({var})")), "{var} is cleared in {stop}()");
    }
    let r = js_fn_body(APP_JS, "refresh");
    assert!(js_fn_body(APP_JS, "wantedPolls").contains("pollsFor({ tab: state.tab, perms: state.perms, hidden: document.hidden"));
    for want in ["wantedPolls()", "want.includes(\"stats\")", "want.includes(\"viewers\")", "want.includes(\"connected\")"] {
        assert!(r.contains(want), "refresh: {want}");
    }
}

/// D105: nothing generated goes into the project folder. Scripts name build,
/// toolchain, tool, dev-server and log folders through scripts/paths.sh, and a
/// script that uses those variables loads it (directly or via rust-env.sh).
#[test]
fn scripts_keep_generated_files_out_of_the_project() {
    let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    // These four deal with the old in-project layout on purpose.
    let allowed = ["paths.sh", "cache-migrate.sh", "clean-stale.sh", "doctor.sh"];
    let old = [
        "\".rust",
        " .rust/",
        "-x .rust",
        ".dev/",
        "mkdir -p logs",
        "\"logs/",
        "LOG=\"logs",
        "target/debug/",
        ".cache/cargo",
        "mkdir -p tools",
        "TDIR=target",
    ];
    let vars = ["$TAPKVM_CACHE", "$TAPKVM_LOGS", "$TAPKVM_DEV", "$TAPKVM_TOOLS", "$CARGO_TARGET_DIR"];
    let mut bad = Vec::new();
    let mut files = Vec::new();
    for dir in ["scripts", "scripts/device", "scripts/install", "scripts/preflight", ".githooks"] {
        for e in std::fs::read_dir(root.join(dir)).unwrap().flatten() {
            if e.path().is_file() {
                files.push(e.path());
            }
        }
    }
    for p in files {
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        let Ok(s) = std::fs::read_to_string(&p) else { continue };
        if !allowed.contains(&name.as_str()) {
            for o in old {
                if s.lines().any(|l| !l.trim_start().starts_with('#') && l.contains(o)) {
                    bad.push(format!("{name}: names the in-project folder {o:?}"));
                }
            }
        }
        let uses = vars.iter().any(|v| s.lines().any(|l| !l.trim_start().starts_with('#') && l.contains(v)));
        let loads = s.contains("paths.sh") || s.contains("rust-env.sh");
        // Scripts copied to a device (install, preflight) never build; skip them.
        let device_side = p.parent().is_some_and(|d| d.ends_with("install") || d.ends_with("preflight"));
        if uses && !loads && !device_side && name != "paths.sh" {
            bad.push(format!("{name}: uses the cache variables without loading scripts/paths.sh"));
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// D142: the distributions tested in containers (scripts/lib/distro-images.txt)
/// are real, supported OS profiles whose status says at least
/// `packages-tested`; every supported profile with a public container image is
/// in the list; and docs/PLATFORMS.md names every image.
#[test]
fn tested_distributions_match_the_os_profiles_and_the_docs() {
    let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let list = std::fs::read_to_string(root.join("scripts/lib/distro-images.txt")).unwrap();
    let platforms = std::fs::read_to_string(root.join("docs/PLATFORMS.md")).unwrap();
    let mut listed = BTreeSet::new();
    for line in list.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let f: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(f.len(), 3, "image, profile, package: {line}");
        let (image, profile, kind) = (f[0], f[1], f[2]);
        assert!(["deb", "rpm", "pkg"].contains(&kind), "{line}");
        let os = std::fs::read_to_string(root.join("distros").join(profile).join("os.toml"))
            .unwrap_or_else(|_| panic!("{image}: no distros/{profile}/os.toml"));
        assert!(os.contains("supported = true"), "{image}: distros/{profile} is not supported");
        // test-distros proves the package step on these images (distros/README.md step 5).
        let status = os.lines().find_map(|l| l.strip_prefix("status = ")).unwrap_or_default().trim_matches('"');
        assert!(
            ["packages-tested", "tested"].contains(&status),
            "{image}: distros/{profile}/os.toml says status = \"{status}\", but scripts/test-distros.sh tests its packages: packages-tested"
        );
        let pm = os.lines().find_map(|l| l.strip_prefix("package_manager = ")).unwrap_or_default().trim_matches('"');
        let want = match pm {
            "apt" => "deb",
            "dnf" => "rpm",
            _ => "pkg",
        };
        assert_eq!(kind, want, "{image}: {profile} uses {pm}");
        assert!(platforms.contains(&format!("`{image}`")), "docs/PLATFORMS.md doesn't name {image}");
        listed.insert(profile.to_string());
    }
    // Supported profiles without a public container image of their own.
    let no_image = ["raspios", "armbian"];
    for e in std::fs::read_dir(root.join("distros")).unwrap().flatten() {
        let id = e.file_name().to_string_lossy().into_owned();
        let Ok(os) = std::fs::read_to_string(e.path().join("os.toml")) else { continue };
        if os.contains("supported = true") && !no_image.contains(&id.as_str()) {
            assert!(listed.contains(&id), "distros/{id} is supported but not tested in a container (scripts/lib/distro-images.txt)");
        }
    }
}

/// The scripts the server package ships (scripts/ and deploy/, via `cargo
/// xtask release-tree`) run `awk`: the installer, its steps, the preflight
/// checks and the uninstaller. The installer brings it itself, but anything run
/// later must find it too, so the server .deb and .rpm depend on it (a bare
/// container image had none, found by test-distros).
#[test]
fn packaged_scripts_that_run_awk_get_it_from_the_package() {
    let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    fn walk(d: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() { walk(&p, out) } else { out.push(p) }
        }
    }
    let mut files = vec![];
    for d in ["scripts", "deploy"] {
        walk(&root.join(d), &mut files);
    }
    let runs_awk = |text: &str| {
        text.lines().map(str::trim_start).filter(|l| !l.starts_with('#')).any(|l| {
            l.match_indices("awk").any(|(i, _)| {
                let before = l[..i].chars().last();
                let after = l[i + 3..].chars().next();
                before.is_none_or(|c| " \t|;(&`$".contains(c)) && after.is_some_and(|c| c == ' ' || c == '\'')
            })
        })
    };
    let users: Vec<String> = files
        .iter()
        .filter(|f| std::fs::read_to_string(f).is_ok_and(|t| runs_awk(&t)))
        .map(|f| f.strip_prefix(root).unwrap_or(f).display().to_string())
        .collect();
    assert!(users.iter().any(|f| f.ends_with("install/lib.sh")), "the scanner found no awk in scripts/install/lib.sh: it broke");
    let deb = std::fs::read_to_string(root.join("packaging/deb/tapkvm-server/control.in")).unwrap();
    let depends = deb.lines().find_map(|l| l.strip_prefix("Depends:")).unwrap_or_default();
    assert!(
        depends.split(',').any(|d| d.split('|').map(str::trim).any(|a| ["mawk", "gawk", "original-awk"].contains(&a))),
        "packaging/deb/tapkvm-server/control.in: Depends has no awk ({depends}), but these shipped files run it: {users:?}"
    );
    let rpm = std::fs::read_to_string(root.join("packaging/rpm/tapkvm-server.spec.in")).unwrap();
    let requires = rpm.lines().find_map(|l| l.strip_prefix("Requires:")).unwrap_or_default();
    assert!(
        requires.split(',').map(str::trim).any(|r| r == "gawk" || r == "/usr/bin/awk"),
        "packaging/rpm/tapkvm-server.spec.in: Requires has no awk ({}), but these shipped files run it: {users:?}",
        requires.trim()
    );
}

/// The default-password check (netd_compliance) runs `perl`: every package
/// list installs it, except on apt systems where perl-base is Essential and
/// always there. Arch's minimal image has no perl (found by test-distros, D142).
#[test]
fn every_package_list_brings_perl() {
    let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    for e in std::fs::read_dir(root.join("distros")).unwrap().flatten() {
        let Ok(list) = std::fs::read_to_string(e.path().join("packages")) else { continue };
        let os = std::fs::read_to_string(e.path().join("os.toml")).unwrap();
        if os.contains("package_manager = \"apt\"") {
            continue;
        }
        let names: Vec<&str> = list.lines().filter_map(|l| l.split_whitespace().next()).filter(|w| !w.starts_with('#')).collect();
        assert!(names.contains(&"perl"), "distros/{}/packages doesn't install perl", e.file_name().to_string_lossy());
    }
}

/// D142 accepted risks: recordings on a disk that wears out ask instead of being
/// refused, so neither the code nor the docs keep the old escape hatch or the
/// old "never on the SD card" rule.
#[test]
fn recordings_on_the_system_disk_are_a_question_everywhere() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut bad = vec![];
    for rel in [
        "crates/tapkvm-server/src/recording.rs",
        "crates/tapkvm-server/web/index.html",
        "crates/tapkvm-server/web/app.js",
        "docs/USER-GUIDE.md",
        "docs/OPERATIONS.md",
        "docs/PROTOCOL.md",
        "docs/SETUP.md",
        "docs/DECISIONS.md",
        "README.md",
        "deploy/tapkvm-server.service",
    ] {
        let text = std::fs::read_to_string(root.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"));
        for old in [
            "TAPKVM_RECORD_ALLOW_ROOTFS",
            "refuses the SD card",
            "never on the SD card",
            "Never on the SD card",
            "never an SD card",
            "refuses recordings",
            "never written to the SD card",
            "recordings are refused there",
        ] {
            if text.contains(old) {
                bad.push(format!("{rel}: {old}"));
            }
        }
    }
    assert!(bad.is_empty(), "the old hard rule is still stated: {bad:#?}");
}

/// D142: every `data-cap` note on the page names a probed feature, and the page
/// fills them from `/api/capabilities` with `capabilityNote` (never by hiding a card).
#[test]
fn hardware_notes_name_probed_features() {
    let keys: Vec<&str> = crate::capabilities::Feature::ALL.iter().map(|f| f.key()).collect();
    let used: Vec<&str> = INDEX_HTML.split("data-cap=\"").skip(1).map(|s| &s[..s.find('"').unwrap()]).collect();
    assert!(used.len() >= 4, "notes for the USB controller, capture, encoder and sound: {used:?}");
    for k in ["usb", "capture", "encoder", "audio"] {
        assert!(used.contains(&k), "a note for {k}");
    }
    for k in &used {
        assert!(keys.contains(k), "data-cap=\"{k}\" is not a probed feature ({keys:?})");
    }
    assert!(APP_JS.contains("api(\"/api/capabilities\")") && APP_JS.contains("capabilityNote("), "filled from the probes");
}

/// The body of the function `name` (JavaScript or Rust) in `src` (brace matching).
pub(crate) fn js_fn_body<'a>(src: &'a str, name: &str) -> &'a str {
    let start = src
        .find(&format!("function {name}("))
        .or_else(|| src.find(&format!("fn {name}(")))
        .or_else(|| src.find(&format!("fn {name}<")))
        .unwrap_or_else(|| panic!("function {name} not found"));
    // After the parameter list (which may hold `{ … }` itself).
    let params = start + src[start..].find('(').unwrap();
    let mut close = params;
    let mut parens = 0;
    for (i, ch) in src[params..].char_indices() {
        match ch {
            '(' => parens += 1,
            ')' => {
                parens -= 1;
                if parens == 0 {
                    close = params + i;
                    break;
                }
            }
            _ => {}
        }
    }
    let open = close + src[close..].find('{').unwrap();
    let mut depth = 0;
    for (i, ch) in src[open..].char_indices() {
        match ch {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return &src[open..=open + i];
                }
            }
            _ => {}
        }
    }
    panic!("function {name} not closed")
}

/// Item 3: the recordings card reads the locations (and their free space) on
/// every visit, and its folder line follows the choice as it is typed, built
/// by the same helper as the backups card's.
#[test]
fn the_recordings_folder_line_is_live() {
    let body = js_fn_body(APP_JS, "loadRecording");
    assert!(body.contains("await loadLocations()"), "locations read every time");
    assert!(!body.contains("if (!state.locations)"), "not only the first time (free space went stale)");
    assert!(!body.contains("`Folder: ${r.dir}"), "the line comes from the location and sub-folder");
    assert!(body.contains("showPath(\"rec\")"));
    for (sel, ev) in [("#rec-loc", "change"), ("#rec-sub", "input"), ("#bk-loc", "change"), ("#bk-sub", "input")] {
        let p = if sel.starts_with("#rec") { "rec" } else { "bk" };
        assert!(APP_JS.contains(&format!("on(\"{sel}\", \"{ev}\", () => showPath(\"{p}\"))")), "{sel} {ev}");
    }
    let show = js_fn_body(APP_JS, "showPath");
    assert!(show.contains("recFolderLine(") && show.contains("wearNote("), "one builder for both cards: {show}");
    assert!(INDEX_HTML.contains(r#"id="rec-path""#) && INDEX_HTML.contains(r#"id="rec-wear""#));
}

/// Item 4: the recordings page reaches its folder (maybe a dead share) only
/// through `fsprobe`, never with a direct file-system call in the handler.
#[test]
fn folder_calls_in_request_handlers_have_a_deadline() {
    let ops = include_str!("../api/ops.rs");
    let body = js_fn_body(ops, "recording_status");
    assert!(body.contains("crate::fsprobe::run("), "{body}");
    for direct in ["std::fs::", "read_dir(", "metadata("] {
        assert!(!body.contains(direct), "recording_status calls {direct} directly");
    }
    let start = js_fn_body(ops, "recording_start");
    assert!(!start.contains("crate::recording::check_dir(std::path::Path::new(d))"), "check_dir through fsprobe");
    let prep = js_fn_body(include_str!("../api/hardware.rs"), "prepare_storage_dir");
    assert!(prep.contains("crate::fsprobe::run_change(") && !prep.contains("return std::fs::create_dir_all"), "{prep}");
}

/// Item 7: systemd waits for the helper's save on a system stop longer than
/// that save may take (state check, journal copy, sync), or the save is cut off.
#[test]
fn the_helper_unit_waits_for_its_save() {
    let unit = include_str!("../../../../deploy/tapkvm-netd.service");
    let stop: u64 = unit
        .lines()
        .find_map(|l| l.trim().strip_prefix("TimeoutStopSec="))
        .expect("deploy/tapkvm-netd.service sets TimeoutStopSec")
        .trim()
        .trim_end_matches('s')
        .parse()
        .unwrap();
    let save = crate::netd::shutdown::STATE_TIMEOUT + crate::netd::shutdown::JOURNAL_TIMEOUT + crate::netd::shutdown::SYNC_TIMEOUT;
    assert!(stop > save, "TimeoutStopSec={stop} must be above the save's {save} s");
}

/// Item 9: the viewer dialog exists, shows file text only as text, and a
/// PDF only in a sandboxed frame that can run nothing.
#[test]
fn the_file_viewer_shows_text_as_text_and_pdfs_in_a_sandbox() {
    for id in ["view-dlg", "view-title", "view-body", "view-more", "view-note"] {
        assert!(INDEX_HTML.contains(&format!(r#"id="{id}""#)), "#{id}");
    }
    let open = js_fn_body(APP_JS, "openViewer");
    assert!(
        open.contains("textContent") && !open.contains("innerHTML = text") && !open.contains("innerHTML += text"),
        "text only through textContent"
    );
    let frame = open.find("<iframe").or_else(|| open.find("\"iframe\"")).expect("PDFs in a frame");
    let rest = &open[frame..];
    assert!(rest.contains("sandbox"), "the frame is sandboxed");
    assert!(!open.contains("allow-scripts") && !open.contains("allow-same-origin"), "a sandbox that runs nothing");
    // The rows come from pure.js fileRows (GC3).
    assert!(js_fn_body(APP_JS, "loadDir").contains("fileRows(r)"));
    let dir = js_fn_body(include_str!("../../web/pure.js"), "fileRows");
    assert!(dir.contains("data-view") && dir.contains("viewerKind("), "a View button for what can be shown");
    let rec = js_fn_body(APP_JS, "loadRecording");
    assert!(rec.contains("data-rview"), "recordings can be watched");
}

/// The visible text of an HTML fragment (tags dropped, entities for the
/// common characters decoded, spaces collapsed).
pub(crate) fn visible_text(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for ch in html.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", " ").replace("&times;", "×");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The help paragraphs of the admin page (`<p class="…muted…">`), with their
/// line numbers and visible text, leaving out the "?" details.
pub(crate) fn help_paragraphs() -> Vec<(usize, String)> {
    let mut v = vec![];
    let mut rest = INDEX_HTML;
    let mut base = 0;
    while let Some(i) = rest.find("<p class=\"") {
        let tag_end = i + rest[i..].find('>').unwrap();
        let class = &rest[i + 10..i + 10 + rest[i + 10..].find('"').unwrap()];
        let close = tag_end + rest[tag_end..].find("</p>").unwrap();
        if class.split(' ').any(|c| c == "muted") {
            let line = INDEX_HTML[..base + i].lines().count() + 1;
            v.push((line, visible_text(&rest[tag_end + 1..close])));
        }
        base += close;
        rest = &rest[close..];
    }
    v
}

/// Item 10: a help line is about one sentence; the rest goes behind "?".
#[test]
fn no_help_paragraph_runs_long() {
    let long: Vec<String> = help_paragraphs()
        .into_iter()
        .filter(|(_, t)| t.chars().count() > 160)
        .map(|(l, t)| format!("line {l}: {} chars: {t}", t.chars().count()))
        .collect();
    assert!(long.is_empty(), "help lines over 160 characters (put the detail behind a \"?\"):\n{}", long.join("\n"));
}

/// Item 10: every "?" opens a detail that exists, through the one handler;
/// no help line is there twice.
#[test]
fn help_details_are_wired() {
    let mut seen = std::collections::HashSet::new();
    for part in INDEX_HTML.split("data-hint=\"").skip(1) {
        let id = &part[..part.find('"').unwrap()];
        assert!(seen.insert(id.to_string()), "two \"?\" for {id}");
        assert!(INDEX_HTML.contains(&format!(r#"<div class="hint-detail hidden" id="{id}">"#)), "data-hint=\"{id}\" has no detail");
    }
    assert!(!seen.is_empty());
    assert_eq!(INDEX_HTML.matches("class=\"hint-detail").count(), seen.len(), "every detail has its \"?\"");
    assert_eq!(APP_JS.matches("[data-hint]").count(), 1, "one handler for every \"?\"");
    let mut texts = std::collections::HashMap::new();
    // Placeholders the page fills in ("…") are not help text.
    for (line, t) in help_paragraphs().into_iter().filter(|(_, t)| t.chars().count() > 20) {
        if let Some(first) = texts.insert(t.clone(), line) {
            panic!("the same help line twice (lines {first} and {line}): {t}");
        }
    }
}

/// Item 10: these inputs have a label you can see (not only a placeholder),
/// and these number fields show their unit.
#[test]
fn named_inputs_have_visible_labels_and_units() {
    for id in ["bk-sub", "rec-sub", "rec-max", "ac-name", "ac-note", "mod-filter", "bk-every", "rec-loc"] {
        let tag = INDEX_HTML.find(&format!(r#"id="{id}""#)).unwrap_or_else(|| panic!("#{id}"));
        let wrapped = INDEX_HTML[..tag].rfind("<label").is_some_and(|l| !INDEX_HTML[l..tag].contains("</label>"));
        assert!(wrapped || INDEX_HTML.contains(&format!(r#"for="{id}""#)), "#{id} has no visible label");
    }
    for (id, unit) in [("rec-max", "min"), ("bk-keep", "backups")] {
        let at = INDEX_HTML.find(&format!(r#"id="{id}""#)).unwrap();
        let label_end = at + INDEX_HTML[at..].find("</label>").unwrap();
        assert!(visible_text(&INDEX_HTML[at..label_end]).contains(unit), "#{id} shows its unit ({unit})");
    }
    let usb = INDEX_HTML.find(r#"name="usb_ma""#).unwrap();
    assert!(INDEX_HTML[usb.saturating_sub(200)..usb].contains("(mA)"), "usb_ma shows mA");
}

/// A checkbox label is a flex row: text with bold or code in it must be one
/// span, or each piece becomes its own column (seen in Remote control).
#[test]
fn checkbox_labels_keep_their_text_together() {
    let mut rest = INDEX_HTML;
    while let Some(i) = rest.find("<label class=\"check") {
        let end = i + rest[i..].find("</label>").unwrap();
        let label = &rest[i..end];
        if let Some(inp) = label.find("<input") {
            let after = label[inp..].find('>').map(|j| &label[inp + j + 1..]).unwrap_or("");
            let inline = ["<b>", "<code>", "<i>", "<a ", "<em>", "<strong>"].iter().any(|t| after.contains(t));
            assert!(!inline || after.trim_start().starts_with("<span"), "split label: {label}");
        }
        rest = &rest[end..];
    }
}

/// Item 12: the page shows the server list the device built, not the raw
/// parts concatenated (which listed a router that is also the DHCP server twice).
#[test]
fn the_ntp_line_is_not_built_from_raw_parts() {
    assert!(!APP_JS.contains("...(r.ntp?.dhcp || [])"));
    assert!(APP_JS.contains("ntpServerLine(r.ntp)"));
}

/// Item 13: the Integrations page follows up on a status that is still
/// settling, and a saved password can be removed (and says what empty means).
#[test]
fn integrations_follow_up_and_clear_passwords() {
    let ha = js_fn_body(APP_JS, "loadHa");
    assert!(ha.contains("haPollNeeded(") && ha.contains("setTimeout("), "loadHa schedules the follow-up");
    let af = js_fn_body(APP_JS, "loadAuditForward");
    assert!(af.contains("afPollNeeded(") && af.contains("setTimeout("), "loadAuditForward schedules the follow-up");
    for (name, field) in [("clear_smtp_password", "smtp_password"), ("clear_mqtt_password", "mqtt_password")] {
        assert!(INDEX_HTML.contains(&format!("name=\"{name}\"")), "{name} box");
        // Shown only while a password is saved; the form sends the ticked box.
        let toggle = if field == "smtp_password" { "#al-pw-clear" } else { "#ha-pw-clear" };
        let load = js_fn_body(APP_JS, if field == "smtp_password" { "loadAlerts" } else { "loadHa" });
        assert!(load.contains(toggle), "{toggle} follows the saved state");
        let input = INDEX_HTML.split(&format!("name=\"{field}\"")).nth(1).unwrap().split('>').next().unwrap();
        assert!(input.contains("placeholder=\"empty keeps the saved one\""), "{field}: {input}");
    }
    assert!(!INDEX_HTML.contains("an TapKVM"));
    let ha_form = js_fn_body(APP_JS, "haForm");
    assert!(ha_form.contains("clear_mqtt_password") && ha_form.contains("el.checked"), "haForm sends the box");
    let al = APP_JS.split("bindForm(\"#al-form\"").nth(1).unwrap().split("\n});").next().unwrap();
    assert!(al.contains("el.type === \"checkbox\"") && al.contains("el.checked"), "the alerts form sends the box");
    // Clear-text destinations go through the risk question.
    assert!(APP_JS.contains("withRisk(\"/api/alerts\"") && APP_JS.contains("withRisk(\"/api/audit/forward\""));
}

/// Item 16 F1/F2: ask() reads its form through pure.js formValues (radios by
/// the checked one) and focuses the first box a person can type in; every
/// radio group in a dialog has a default.
#[test]
fn dialogs_read_values_like_a_form() {
    let body = js_fn_body(UI_JS, "ask");
    assert!(body.contains("formValues(") && body.contains("firstFocusable("), "ask() uses the shared helpers");
    assert!(!APP_JS.contains("i.type === \"checkbox\" ? i.checked : i.value"), "no hand-made value reading (radios)");
    // Each radio group in a template: at least one radio carries `checked`.
    let mut groups: std::collections::BTreeMap<String, bool> = Default::default();
    for (i, _) in APP_JS.match_indices("type=\"radio\"") {
        let open = APP_JS[..i].rfind('<').unwrap();
        let close = i + APP_JS[i..].find('>').unwrap();
        let tag = &APP_JS[open..close];
        let name = tag.split("name=\"").nth(1).and_then(|x| x.split('"').next()).unwrap_or("").to_string();
        *groups.entry(name).or_default() |= tag.contains("checked");
    }
    assert!(!groups.is_empty());
    for (g, has) in groups {
        assert!(has, "radio group {g} has no default");
    }
}

/// Item 16 F15/F16: one set of page components (toast, dialogs, inline
/// field errors, the form submit path) in web/ui.js, shared by the admin
/// page and the setup page; app.js and setup.js keep no copy. Forms are
/// checked by pure.js `validateForm`, never by the browser's bubbles.
#[test]
fn page_components_live_in_ui_js() {
    for f in ["toast", "dialog", "confirmDialog", "ask", "fieldList", "bindForm", "checkForm", "showFieldErrors", "formError"] {
        assert!(UI_JS.contains(&format!("function {f}(")), "ui.js defines {f}");
        for (name, src) in [("app.js", APP_JS), ("setup.js", SETUP_JS)] {
            assert!(!src.contains(&format!("function {f}(")), "{name} keeps its own {f}");
        }
    }
    for (name, src) in [("app.js", APP_JS), ("setup.js", SETUP_JS)] {
        assert!(!src.contains("const $ =") && !src.contains("const esc ="), "{name} keeps its own $ or esc");
    }
    // Load order: pure.js, ui.js, then the page's own script.
    for (name, html, own) in [("index.html", INDEX_HTML, "/app.js"), ("setup.html", SETUP_HTML, "/setup.js")] {
        let at = |s: &str| html.find(&format!("<script src=\"{s}\"")).unwrap_or_else(|| panic!("{name} loads {s}"));
        assert!(at("/pure.js") < at("/ui.js") && at("/ui.js") < at(own), "{name}: pure.js, ui.js, {own}");
    }
    let ask = js_fn_body(UI_JS, "ask");
    assert!(ask.contains("<form id=\"ask-form\" novalidate>") && ask.contains("checkForm("), "ask() checks its form itself");
    let check = js_fn_body(UI_JS, "checkForm");
    assert!(check.contains("validateForm(") && check.contains("showFieldErrors("), "{check}");
    let bind = js_fn_body(UI_JS, "bindForm");
    assert!(bind.contains("noValidate = true") && bind.contains("checkForm(") && bind.contains("preventDefault()"), "{bind}");
    // The setup page: the same dialogs, no error line of its own.
    assert!(
        SETUP_HTML.contains("<dialog id=\"dlg\">") && SETUP_HTML.contains("<dialog id=\"confirm\""),
        "setup.html has the page's dialogs"
    );
    assert!(
        !SETUP_JS.contains("showErr") && !SETUP_HTML.contains("id=\"err\""),
        "setup.js shows errors with toast, dialog and inline errors"
    );
    assert!(SETUP_JS.contains("bindForm(\"#f\""), "setup.js submits through bindForm");
    // Toasts are announced: errors as alerts, the rest as status.
    let toast = js_fn_body(UI_JS, "toast");
    assert!(toast.contains("\"alert\"") && toast.contains("\"status\""), "{toast}");
}

/// Split `s` at commas outside brackets and strings.
fn split_top_commas(s: &str) -> Vec<&str> {
    let (mut out, mut depth, mut start, mut quote) = (vec![], 0i32, 0, None::<char>);
    for (i, ch) in s.char_indices() {
        match (quote, ch) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'' | '`') => quote = Some(ch),
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') => depth -= 1,
            (None, ',') if depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out.into_iter().map(str::trim).filter(|x| !x.is_empty()).collect()
}

/// P-C6: route() hands each page's loader to guard(), which reports a
/// failure only if the loader's promise carries it. So each loader is a
/// function reference, an arrow that returns the load, or an async arrow
/// that awaits every load it starts (directly or through Promise.all).
#[test]
fn page_loaders_report_their_failures() {
    let body = js_fn_body(APP_JS, "route");
    let map = body.split("const loaders = {").nth(1).expect("route() has a loaders map");
    let mut depth = 1;
    let end = map
        .char_indices()
        .find(|(_, c)| {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
            depth == 0
        })
        .unwrap()
        .0;
    let entries: String = map[..end].lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n");
    let mut bad = vec![];
    for e in split_top_commas(&entries) {
        let (key, val) = e.split_once(':').unwrap_or_else(|| panic!("loader entry {e}"));
        let val = val.trim();
        let is_ref = val.chars().all(|c| c.is_alphanumeric() || c == '_');
        let block = val.split_once("=>").map(|(_, b)| b.trim()).filter(|b| b.starts_with('{'));
        let ok = match block {
            None => is_ref || val.contains("=>"),
            Some(b) => {
                val.starts_with("async")
                    && b.match_indices(|c: char| c.is_alphabetic()).all(|(i, _)| {
                        let rest = &b[i..];
                        let starts_word = i == 0 || !b[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == '.');
                        let is_load = starts_word && (rest.starts_with("load") || rest.starts_with("verify")) && rest.contains('(');
                        !is_load || {
                            let before = b[..i].trim_end();
                            before.ends_with("await") || before.ends_with("tasks.push(")
                        }
                    })
            }
        };
        if !ok {
            bad.push(format!("{}: {val}", key.trim()));
        }
    }
    assert!(bad.is_empty(), "loaders whose failure guard() never sees:\n{}", bad.join("\n"));
}

/// P-C7: a running Lynis scan is followed by one poll at a time, only while
/// Security checks is open; leaving the page or signing out stops it.
#[test]
fn the_lynis_poll_is_one_and_stops_when_leaving() {
    let body = js_fn_body(APP_JS, "loadLynis");
    assert!(body.contains("lyPoll.schedule(") && body.contains("state.tab === \"compliance\""), "{body}");
    assert!(js_fn_body(APP_JS, "route").contains("lyPoll.cancel("), "route() stops it when leaving");
    assert!(js_fn_body(APP_JS, "showLogin").contains("lyPoll.cancel("), "signing out stops it");
}

/// P-C13: one failed file doesn't stop the others, and the file picker is
/// cleared and the folder listed again whatever happens.
#[test]
fn files_upload_goes_on_after_a_failure() {
    let h = APP_JS.split("on(\"#fm-upload\", \"change\"").nth(1).expect("upload handler").split("\n}));").next().unwrap();
    let fin = h.find("finally").expect("a finally block");
    assert!(h[fin..].contains(".value = \"\"") && h[fin..].contains("loadDir(state.fmPath)"), "{h}");
    let lp = h.find("for (").expect("a loop over the files");
    assert!(h[lp..].contains("catch (err)") && h[lp..].contains("toast("), "each file's failure is shown and the loop goes on: {h}");
    assert!(h.contains("uploadPlan("), "the plan comes from pure.js");
}

/// P-C14: a name the folder already has is asked about before any byte is
/// sent, and then sent once with overwrite (the server's refusal, which
/// reads the whole upload first, stays only for a file that appeared since).
#[test]
fn files_upload_asks_before_sending_over_an_existing_name() {
    let h = APP_JS.split("on(\"#fm-upload\", \"change\"").nth(1).expect("upload handler").split("\n}));").next().unwrap();
    let ask = h.find("if (exists && !await replace(").expect("the plan's `exists` is asked about");
    let first_send = h.find("await send(").expect("an upload");
    assert!(ask < first_send, "asked before sending: {h}");
    assert!(h.contains("const replace = (dest) => confirmDialog("), "with the page's dialog: {h}");
    assert!(h.contains("&overwrite=${"), "the first send carries the answer: {h}");
}

/// P-C15: a search answered late never replaces the newer one: loadLogs
/// and loadAudit number each request and drop answers that aren't the
/// newest before touching the list (pure.js latestOnly).
#[test]
fn log_and_audit_searches_drop_stale_answers() {
    for (f, seq) in [("loadLogs", "logSeq"), ("loadAudit", "auditSeq")] {
        let b = js_fn_body(APP_JS, f);
        let next = b.find(&format!("{seq}.next()")).unwrap_or_else(|| panic!("{f} numbers its request"));
        let api = b.find("await api(").unwrap();
        let check = b.find(&format!("{seq}.isLatest(")).unwrap_or_else(|| panic!("{f} checks the answer"));
        let touch = b.find("innerHTML").unwrap_or(b.len()).min(b.find("appendChild").unwrap_or(b.len()));
        assert!(next < api && api < check && check < touch, "{f}: {b}");
        assert!(APP_JS.contains(&format!("const {seq} = latestOnly()")), "{seq}");
    }
}

/// P-C17: the code is asked for only when the elevation is missing or about
/// to run out: elevate() is called by api() (on elevation_required), by
/// ensureElevated(), and before an upload whose bytes must not go out first.
#[test]
fn the_code_is_asked_for_only_when_needed() {
    let mut from = 0;
    let mut bad = vec![];
    while let Some(p) = APP_JS[from..].find("await elevate()") {
        let at = from + p;
        from = at + 1;
        let line_start = APP_JS[..at].rfind('\n').map_or(0, |i| i + 1);
        let line = &APP_JS[line_start..APP_JS[at..].find('\n').map_or(APP_JS.len(), |i| at + i)];
        let in_fn = |f: &str| {
            let b = js_fn_body(APP_JS, f);
            let s = APP_JS.find(b).unwrap();
            (s..s + b.len()).contains(&at)
        };
        let upload_precheck = line.contains("if (Date.now() > state.elevatedUntil) await elevate();");
        if !(in_fn("api") || in_fn("ensureElevated") || upload_precheck) {
            bad.push(line.trim().to_string());
        }
    }
    assert!(bad.is_empty(), "elevate() asks even while elevated; use ensureElevated():\n{}", bad.join("\n"));
}

/// P-C19: after *Run scan* the page shows the new report, not one picked
/// earlier with *View*: the handler and the follow-up of a scan started here
/// ask for the newest (`loadLynis(null)`; the server's default is the newest).
#[test]
fn a_scan_started_here_shows_its_report() {
    let run = APP_JS.split("on(\"#ly-run\", \"click\"").nth(1).expect("run handler").split("\n}));").next().unwrap();
    assert!(run.contains("ly.started = true") && run.contains("loadLynis(null)"), "{run}");
    let body = js_fn_body(APP_JS, "loadLynis");
    assert!(body.contains("loadLynis(ly.started ? null : undefined)"), "the follow-up keeps to the newest: {body}");
    assert!(body.contains("if (!r.running) ly.started = false"), "{body}");
}

/// P-B3: Run now on a restart job asks first in the page's own dialog, like
/// System → Maintenance → Reboot, and the jobs list says which jobs restart.
#[test]
fn run_now_on_a_restart_job_asks_first() {
    let body = js_fn_body(APP_JS, "loadJobs");
    let at = body.find("[data-jbrun]").expect("the Run now handler");
    let handler = &body[at..];
    let handler = &handler[..handler.find("applyPerms(").unwrap_or(handler.len())];
    let ask = handler.find("confirmDialog(").expect("Run now asks with confirmDialog for a restart job");
    let send = handler.find("/run`").expect("the run request");
    assert!(ask < send, "asked before the request: {handler}");
    assert!(handler.contains(".reboot") && handler.contains("danger: true") && handler.contains("check: true"), "{handler}");
    let (app, _rx) = super::test_app();
    for j in crate::jobs::JOBS {
        let v = crate::jobs::view(&app, j);
        assert_eq!(v["reboot"] == true, ["reboot_daily", "reboot_weekly"].contains(&j.id), "{}", j.id);
    }
}

/// GB5: SYSTEM_LOADS names every read the System page's loaders make on
/// entry (their own `api("/api/…")` GETs and those of the load functions
/// they call), and nothing they don't.
#[test]
fn the_system_load_table_lists_every_read() {
    let mut c = super::js::page();
    let loads: Vec<serde_json::Value> = serde_json::from_str(&super::js::js(&mut c, "SYSTEM_LOADS")).unwrap();
    let names: BTreeSet<String> = loads.iter().map(|l| l["load"].as_str().unwrap().to_string()).collect();
    // GETs in a function body, following calls to other load functions (not loadKeys: on click).
    fn gets(name: &str, seen: &mut BTreeSet<String>, out: &mut BTreeSet<String>) {
        if !seen.insert(name.to_string()) {
            return;
        }
        let body = js_fn_body(APP_JS, name);
        for part in body.split("api(\"").skip(1) {
            let path: String = part.chars().take_while(|c| *c != '"').collect();
            let rest = &part[path.len()..];
            if path.starts_with("/api/") && rest.starts_with("\")") {
                out.insert(path.split('?').next().unwrap().to_string());
            }
        }
        for part in body.split("load").skip(1) {
            let f: String = part.chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
            if f.starts_with(|c: char| c.is_ascii_uppercase()) && f != "Keys" && APP_JS.contains(&format!("function load{f}(")) {
                gets(&format!("load{f}"), seen, out);
            }
        }
    }
    for n in &names {
        assert!(APP_JS.contains(&format!("function {n}(")), "{n} is not an app.js function");
        let (mut seen, mut found) = (BTreeSet::new(), BTreeSet::new());
        gets(n, &mut seen, &mut found);
        let listed: BTreeSet<String> =
            loads.iter().filter(|l| l["load"] == n.as_str()).map(|l| l["get"].as_str().unwrap().to_string()).collect();
        assert_eq!(found, listed, "{n}: the GETs it makes vs SYSTEM_LOADS");
    }
}

/// P-B14: the Linux users table: a click on a row shows that user's keys
/// (the passwordless-sudo switch in it doesn't), deleting the user whose keys
/// are shown closes the keys card, and the keys reload is guarded.
#[test]
fn the_linux_users_table_opens_keys_and_forgets_a_deleted_user() {
    let body = js_fn_body(APP_JS, "loadLinuxUsers");
    let rows = body.find("[data-keys]").expect("rows open the keys on click");
    assert!(body[rows..].contains("guard(loadKeys)(row.dataset.keys)"), "{body}");
    assert!(body.contains("stopPropagation()"), "the switch doesn't open the keys");
    let del = &body[body.find("[data-ldel]").expect("delete handler")..];
    let del = &del[..del.find("const sd").unwrap_or(del.len())];
    assert!(del.contains("state.keysUser = null") && del.contains("#keys-card"), "deleting forgets the shown user: {del}");
    assert!(body.contains("guard(() => loadKeys(state.keysUser))") || body.contains("guard(loadKeys)(state.keysUser)"), "{body}");
}

/// The Lynis page shows what TapKVM already answers (`report.handled`) on its
/// own tab, through the escaping row builder.
#[test]
fn lynis_handled_findings_have_their_tab() {
    assert!(INDEX_HTML.contains(r#"data-ly="handled">Handled by TapKVM</a>"#), "the tab");
    let body = super::consistency::js_fn_body(APP_JS, "showLynis");
    assert!(body.contains(r#"ly.filter === "handled""#) && body.contains("lynisHandledRows(r.report?.handled"), "{body}");
}

/// D145: openSUSE is not supported from 1.0.15. Nothing installs, tests or
/// runs zypper any more: only the profile that refuses openSUSE names it.
#[test]
fn opensuse_is_gone_except_its_refusal() {
    let root = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    fn walk(d: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() { walk(&p, out) } else { out.push(p) }
        }
    }
    let mut files = vec![];
    for d in ["crates/tapkvm-server/src", "crates/tapkvm-client/src", "scripts", "packaging", "deploy", "distros", ".github"] {
        walk(&root.join(d), &mut files);
    }
    let me = root.join("crates/tapkvm-server/src/tests/consistency.rs");
    let mut bad = vec![];
    for f in files {
        // The refusal itself, and the detection tests that check it.
        // (Documents may say that it is not supported.)
        if f == me
            || f.starts_with(root.join("distros/opensuse"))
            || f == root.join("crates/tapkvm-server/src/distro/mod.rs")
            || f.extension().is_some_and(|e| e == "md")
        {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&f) else { continue };
        let lower = text.to_lowercase();
        for word in ["zypper", "opensuse", "tumbleweed"] {
            if lower.contains(word) {
                bad.push(format!("{} names {word}", f.strip_prefix(root).unwrap().display()));
            }
        }
    }
    assert!(bad.is_empty(), "openSUSE left in:\n{}", bad.join("\n"));
    assert!(!root.join("distros/opensuse-microos").exists() && !root.join("distros/opensuse/packages").exists());
}

/// 1.3.0: every class that depends on a width is in the built stylesheet (a wrong name does
/// nothing, and a form then has one column on every screen), and the forms of a page follow the
/// width of their card, not the window's: the sidebar takes a part of the window.
#[test]
fn the_width_classes_of_the_page_exist_and_follow_the_card() {
    let css = include_str!("../../web/app.css");
    let main = &INDEX_HTML[INDEX_HTML.find("<main").unwrap()..];
    let mut seen = 0;
    for list in INDEX_HTML.split("class=\"").skip(1).map(|s| s.split('"').next().unwrap()) {
        for class in list.split_whitespace().filter(|c| c.contains(':') && !c.starts_with("dark:")) {
            let escaped: String = class
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c.to_string() } else { format!("\\{c}") })
                .collect();
            assert!(css.contains(&format!(".{escaped}")), "{class} is not in app.css");
            seen += usize::from(class.starts_with('@'));
        }
    }
    assert!(seen > 20, "{seen}");
    for class in main.split("class=\"").skip(1).flat_map(|s| s.split('"').next().unwrap().split_whitespace()) {
        assert!(!class.contains(":grid-cols") || class.starts_with('@'), "columns by the width of the window: {class}");
    }
    // Tables that stay readable in the narrow cards of the dashboard, and the bell at the far right.
    assert!(css.contains("tbl-small") && INDEX_HTML.contains(r#"class="tbl tbl-small" id="dw-if-table""#));
    assert!(INDEX_HTML.find(r#"id="btn-logout""#).unwrap() < INDEX_HTML.find(r#"id="btn-bell""#).unwrap());
}
