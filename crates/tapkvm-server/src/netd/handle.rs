//! One request from the server in, one answer out: the root helper's request
//! table. Arguments are validated here before anything runs as root.
//!
//! Part of the root helper (`netd/mod.rs`).

use super::*;

impl Netd {
    /// Receive a package, check and unpack it, keep a database copy and start
    /// the update job (crate::update, D89).
    pub(super) async fn update_apply<R: tokio::io::AsyncBufRead + Unpin>(
        &self,
        r: &mut R,
        size: u64,
        db_snapshot: &str,
        allow_downgrade: bool,
        allow_package_managed: bool,
    ) -> admin::Res {
        if size > tapkvm_pkg::MAX_TOTAL {
            admin::drain(r, size).await;
            anyhow::bail!("file too large for an update package");
        }
        if let Err(e) = crate::update::refuse_if_package_managed(allow_package_managed) {
            admin::drain(r, size).await;
            return Err(e);
        }
        let snap = match admin::handed_over(db_snapshot, ".db") {
            Ok(p) => p,
            Err(e) => {
                admin::drain(r, size).await;
                return Err(e.into());
            }
        };
        let dir = std::path::Path::new(crate::update::BASE).join("releases");
        std::fs::create_dir_all(&dir)?;
        let pkg = dir.join(format!(".upload-{:016x}.tapkvmpkg", rand::random::<u64>()));
        admin::receive(r, size, &pkg).await?;
        let db = self.cfg.db_path();
        let res = tokio::task::spawn_blocking(move || {
            let staged = crate::update::stage_for_server(&pkg, allow_downgrade);
            let _ = std::fs::remove_file(&pkg);
            let to = staged?;
            crate::update::begin_from(&to, move || Ok(snap), &db).map(|s| (to, s))
        })
        .await?;
        let (to, s) = res?;
        self.event("warn", format!("update to {} started: TapKVM restarts in a moment", s.to)).await;
        Ok(serde_json::json!({ "release": to.file_name().map(|n| n.to_string_lossy().into_owned()), "state": s }))
    }

    /// D133: the newest GitHub release's package, then exactly the uploaded
    /// package's path: staged (signature, checksums, CPU, version) and applied
    /// by its own job with rollback.
    async fn update_github(
        &self,
        repo: &str,
        db_snapshot: &str,
        allow_package_managed: bool,
        reinstall: bool,
    ) -> anyhow::Result<serde_json::Value> {
        crate::update::refuse_if_package_managed(allow_package_managed)?;
        let snap = admin::handed_over(db_snapshot, ".db")?;
        let dir = std::path::Path::new(crate::update::BASE).join("releases");
        let (pkg, name) = crate::update_github::download(repo, &dir, reinstall).await?;
        let db = self.cfg.db_path();
        let res = tokio::task::spawn_blocking(move || {
            let staged = crate::update::stage_for_server(&pkg, false);
            let _ = std::fs::remove_file(&pkg);
            let to = staged?;
            crate::update::begin_from(&to, move || Ok(snap), &db).map(|s| (to, s))
        })
        .await?;
        let (to, s) = res?;
        let what = if reinstall { "reinstall of" } else { "update to" };
        self.event("warn", format!("{what} {} from GitHub ({name}) started: TapKVM restarts in a moment", s.to)).await;
        Ok(serde_json::json!({ "release": to.file_name().map(|n| n.to_string_lossy().into_owned()), "package": name, "state": s }))
    }

    pub(super) async fn handle(self: Arc<Self>, req: NetdRequest) -> NetdResponse {
        // D136: a job whose tool this system lacks is refused in one sentence.
        static RUNTIME: std::sync::OnceLock<crate::distro::runtime::Runtime> = std::sync::OnceLock::new();
        let rt = RUNTIME.get_or_init(|| {
            let r = crate::distro::runtime::here();
            for p in crate::distro::runtime::problems(&r) {
                tracing::warn!("{p}");
            }
            r
        });
        // D142: the request's own arguments first, then whether this machine
        // can do it at all, then which tool it lacks: the answer is the same
        // on every host, and a bad argument never waits for a tool check.
        if let Some(why) = bad_arguments(&req) {
            return NetdResponse::err(why);
        }
        if matches!(req, NetdRequest::StartHotspot) {
            let cap = self.wifi_cap().await;
            if !cap.present
                && let Some(why) = cap.hotspot_unavailable
            {
                return NetdResponse::err(why);
            }
        }
        if let Some(why) = crate::distro::runtime::refusal(rt, &req) {
            return NetdResponse::err(why);
        }
        self.serve(req).await
    }

    /// The request table itself, once [`Netd::handle`]'s checks passed.
    pub(super) async fn serve(self: Arc<Self>, req: NetdRequest) -> NetdResponse {
        match req {
            NetdRequest::Status => NetdResponse::ok(self.status().await),
            NetdRequest::Scan => {
                let _op = self.op.lock().await;
                let iface = self.iface().to_string();
                let in_hotspot = self.st.lock().await.mode == Mode::Hotspot;
                if in_hotspot {
                    self.hotspot_down().await;
                    self.pause(Duration::from_secs(2)).await;
                }
                let asleep = !in_hotspot && crate::netd_compliance::wifi_not_wanted();
                if asleep {
                    self.wifi_radio_on().await;
                    self.pause(Duration::from_secs(3)).await;
                }
                let saved = saved_wifi().await;
                let res = scan(&iface, &saved).await;
                if asleep {
                    self.wifi_radio_rest().await;
                }
                if in_hotspot && let Err(e) = self.hotspot_up("rescan finished").await {
                    return NetdResponse::err(format!("hotspot restart failed: {e}"));
                }
                match res {
                    Ok(n) => {
                        self.st.lock().await.networks = n.clone();
                        NetdResponse::ok(json!({ "networks": n }))
                    }
                    Err(e) => NetdResponse::err(e),
                }
            }
            NetdRequest::Connect { ssid, password, hidden } => {
                let me = self.clone();
                nm::spawn(me.connect(ssid, password, hidden));
                NetdResponse::ok(json!({"started": true}))
            }
            NetdRequest::Forget { ssid } => match delete_wifi_profile(&ssid).await {
                Ok(_) => {
                    self.event("info", format!("forgot Wi-Fi '{ssid}'")).await;
                    NetdResponse::ok(json!({}))
                }
                Err(e) => NetdResponse::err(e),
            },
            NetdRequest::SetHotspot { password, ssid, reset_ssid } => {
                if let Some(p) = &password
                    && let Err(e) = write_secret(&self.cfg.network.hotspot_password_file, p)
                {
                    return NetdResponse::err(e);
                }
                if let Some(s) = &ssid
                    && let Err(e) = write_secret(&self.host.ssid_file.to_string_lossy(), s)
                {
                    return NetdResponse::err(e);
                }
                // Back to the default name: the saved one goes.
                if reset_ssid
                    && ssid.is_none()
                    && let Err(e) = std::fs::remove_file(&self.host.ssid_file)
                    && e.kind() != std::io::ErrorKind::NotFound
                {
                    return NetdResponse::err(format!("cannot remove {}: {e}", self.host.ssid_file.display()));
                }
                self.event("info", "hotspot settings changed".into()).await;
                if self.st.lock().await.mode == Mode::Hotspot {
                    let _op = self.op.lock().await;
                    if let Err(e) = self.hotspot_up("settings changed").await {
                        return NetdResponse::err(e);
                    }
                }
                NetdResponse::ok(json!({}))
            }
            NetdRequest::StartHotspot => {
                let _op = self.op.lock().await;
                match self.hotspot_up("started by admin").await {
                    Ok(_) => NetdResponse::ok(json!({})),
                    Err(e) => NetdResponse::err(e.to_string().trim_start_matches(NO_HOTSPOT)),
                }
            }
            NetdRequest::SetRadio { wifi, bluetooth } => {
                let mut r = Ok(());
                if let Some(choice) = wifi {
                    r = self.set_wifi(choice).await;
                }
                if let (Ok(()), Some(on)) = (&r, bluetooth) {
                    r = self.set_bluetooth(on).await;
                }
                match r {
                    Ok(()) => NetdResponse::ok(json!({})),
                    Err(e) => NetdResponse::err(e),
                }
            }
            NetdRequest::StopHotspot => {
                let _op = self.op.lock().await;
                // A box that does not use Wi-Fi has nothing to join (D220).
                if crate::netd_compliance::wifi_not_wanted() {
                    self.hotspot_leave("stopped by admin").await;
                    return NetdResponse::ok(json!({}));
                }
                self.hotspot_down().await;
                if self.try_saved().await {
                    let d = device_state(self.iface()).await;
                    self.enter_client_mode(d.wifi_connection).await;
                    NetdResponse::ok(json!({}))
                } else {
                    let _ = self.hotspot_up("saved networks unreachable").await;
                    NetdResponse::err("no saved network is reachable, so the hotspot started again")
                }
            }
            NetdRequest::ReloadCaptureModules => match self.reload_capture_modules(&crate::board::current().capture.modules).await {
                Ok(list) => {
                    self.event("info", format!("reloaded capture kernel modules: {list}")).await;
                    NetdResponse::ok(json!({ "modules": list }))
                }
                Err(e) => {
                    self.event("error", format!("capture module reload failed: {e}")).await;
                    NetdResponse::err(e)
                }
            },
            // The server turns the code into a question (`risk::from_helper`).
            NetdRequest::Reboot if crate::netd_packages::running() => NetdResponse::err(format!(
                "[{}] The system updates are running. The restart would wait up to 30 minutes for the step that runs, and leave the updates half done.",
                crate::risk::REBOOT_UPDATES
            )),
            NetdRequest::Reboot => self.reboot(&["reboot"]).await,
            NetdRequest::SystemUpdatesCheck => typed(crate::netd_packages::check(&self.cfg.server.data_dir).await),
            NetdRequest::SystemUpdatesStart => match crate::netd_packages::start(&self.cfg.server.data_dir).await {
                Ok(s) => {
                    if s.id.is_some() {
                        // The helper's own line, as for a shell (`terminal.shell`): also when
                        // the server did not record who asked.
                        self.audited("info", "system.updates_run", "system updates started".into()).await;
                    }
                    typed(s)
                }
                Err(e) => NetdResponse::err(format!("{e:#}")),
            },
            NetdRequest::SystemUpdatesStatus => typed(crate::netd_packages::status().await),
            NetdRequest::SystemUpdatesLog { id } => match crate::netd_packages::log(id) {
                Ok(l) => typed(l),
                Err(e) => NetdResponse::err(e.to_string()),
            },
            NetdRequest::SecurityUpdatesStatus => typed(crate::netd_packages::security_status().await),
            NetdRequest::RestartNeed => typed(crate::kernels::restart_need()),
            // `-i`: also past the run's own wish not to shut down. systemd still
            // waits for the step that runs, 30 minutes at most (`unit_args`).
            NetdRequest::RebootDuringUpdates => self.reboot(&["reboot", "-i"]).await,
            NetdRequest::RestartServer => {
                let me = self.clone();
                nm::spawn(async move {
                    me.pause(Duration::from_millis(500)).await;
                    let _ = cmd("systemctl", &["restart", "tapkvm-server"], 30).await;
                });
                NetdResponse::ok(json!({}))
            }
            // ---- privileged admin operations (netd_admin.rs)
            NetdRequest::LinuxUsers => admin::respond(admin::linux_users().await),
            NetdRequest::ShareSave { share, password } => {
                let r = crate::netd_shares::save(&share, password.as_deref()).await;
                if r.is_ok() {
                    self.event("info", format!("network share '{}' mounted at {}", share.name, share.mount_point())).await;
                }
                admin::respond(r)
            }
            NetdRequest::ShareRemove { name } => {
                let r = crate::netd_shares::remove(&name).await;
                if r.is_ok() {
                    self.event("info", format!("network share '{name}' removed")).await;
                }
                admin::respond(r)
            }
            NetdRequest::SharesKeep { names } => {
                let r = crate::netd_shares::keep_only(&names).await;
                if let Ok(v) = &r
                    && v["removed"].as_array().is_some_and(|a| !a.is_empty())
                {
                    self.event("info", format!("network shares removed after a restore: {}", v["removed"])).await;
                }
                admin::respond(r)
            }
            NetdRequest::ShareStatus { names } => admin::respond(crate::netd_shares::status(&names).await),
            NetdRequest::LynisReport { id } => admin::respond(crate::netd_compliance::lynis_report(id).await),
            NetdRequest::FirewallOthers { ports } => admin::respond(crate::netd_firewall::others_blocking(&ports).await),
            NetdRequest::FirewallOthersOpen { ports } => {
                let r = crate::netd_firewall::others_open(&ports).await;
                if r.is_ok() {
                    self.event("info", format!("opened {} port(s) in the other firewall manager", ports.len())).await;
                }
                admin::respond(r)
            }
            NetdRequest::HealthProbe => NetdResponse::ok(crate::netd_health::probe().await),
            NetdRequest::DiskReadTest { from } => admin::respond(crate::netd_health::disk_read_test(from).await),
            NetdRequest::RtcWrite { device } => match crate::hwtrust::rtc::write_system_time(&device) {
                Ok(()) => NetdResponse::ok(serde_json::json!({ "device": device })),
                Err(e) => NetdResponse::err(e.to_string()),
            },
            NetdRequest::HardeningReapply { ids } => {
                NetdResponse::ok(json!({ "reapplied": crate::netd_hardening::reapply_drifted(&ids).await }))
            }
            NetdRequest::LynisUpdate => admin::respond(crate::netd_lynis::update(false).await.map(|m| json!({ "message": m }))),
            NetdRequest::Tunnel { action, token } => admin::respond(match (action.as_str(), token) {
                ("on", Some(t)) => crate::netd_tunnel::on(&t).await,
                ("off", _) => crate::netd_tunnel::off().await,
                ("status", _) => crate::netd_tunnel::status().await,
                ("update", _) => crate::netd_tunnel::update(true).await,
                _ => Err(anyhow::anyhow!("unknown tunnel action")),
            }),
            NetdRequest::LynisDelete { id } => admin::respond(crate::netd_compliance::lynis_delete(id)),
            NetdRequest::UsbList => admin::respond(crate::netd_usb::list().await),
            NetdRequest::UsbAdd { uuid } => admin::respond(crate::netd_usb::add(&uuid).await),
            NetdRequest::UsbRemove { id } => admin::respond(crate::netd_usb::remove(&id).await),
            NetdRequest::StorageDir { path } => admin::respond(crate::netd_usb::storage_dir(&path, &self.cfg.server.data_dir).await),
            NetdRequest::ComplianceProbe => {
                let mut r = crate::netd_compliance::probe().await;
                if let Ok(v) = &mut r {
                    v["hotspot_default_password"] = json!(self.hotspot_password() == crate::auth::OLD_HOTSPOT_DEFAULT);
                    // D107: can a new device open this device's backups?
                    v["backup_recovery"] = json!(crate::backup_crypt::key_paths().1.exists());
                    // Ethernet-only boards and PCs: no hotspot to check.
                    let cap = self.wifi_cap().await;
                    v["wifi_present"] = json!(cap.present);
                    v["hotspot_unavailable"] = json!(cap.hotspot_unavailable);
                }
                admin::respond(r)
            }
            NetdRequest::ToolsStatus => admin::respond(crate::netd_tools::status().await),
            NetdRequest::ToolRemove { tool } => {
                let r = crate::netd_tools::remove(&tool).await;
                if r.is_ok() {
                    self.event("info", format!("{tool} removed")).await;
                }
                admin::respond(r)
            }
            NetdRequest::Fail2banStatus => admin::respond(crate::netd_tools::fail2ban_status().await),
            NetdRequest::Fail2banUnban { jail, ip } => admin::respond(crate::netd_tools::fail2ban_unban(&jail, &ip).await),
            NetdRequest::Fail2banSettings { limits } => admin::respond(crate::netd_tools::fail2ban_settings(&limits).await),
            NetdRequest::HardwareRoot => NetdResponse::ok(crate::hwinfo::root_facts(std::path::Path::new("/"))),
            NetdRequest::DeviceDigest => NetdResponse::ok(json!({ "digest": crate::boxid::digest(std::path::Path::new("/")) })),
            NetdRequest::NeedrestartStatus => admin::respond(crate::netd_tools::needrestart_status().await),
            NetdRequest::NeedrestartRestart { service } => admin::respond(crate::netd_tools::needrestart_restart(&service).await),
            NetdRequest::NeedrestartMode { mode } => admin::respond(crate::netd_tools::needrestart_mode(&mode).await),
            NetdRequest::ListbugsCheck => admin::respond(crate::netd_tools::listbugs_check()),
            NetdRequest::ListbugsResult => admin::respond(crate::netd_tools::listbugs_result()),
            NetdRequest::ComplianceFix { id } => {
                let r = match id.as_str() {
                    // Package installs can outlast a request: run them in the background.
                    "lynis_install" => crate::netd_compliance::in_background("lynis_install", crate::netd_compliance::install_lynis()),
                    // The message is what the job history shows.
                    "lynis_scan" => crate::netd_compliance::start_lynis().await.map(|mut v| {
                        v["message"] = json!("The scan started. It takes several minutes. Security checks shows the result.");
                        v
                    }),
                    "updates_on" => {
                        crate::netd_compliance::in_background("updates_on", crate::netd_compliance::enable_unattended_upgrades())
                    }
                    "wifi_unblock" => crate::netd_compliance::unblock_wifi().await,
                    "firewall_install" => {
                        crate::netd_compliance::in_background("firewall_install", crate::netd_compliance::install_packages(&["nftables"]))
                    }
                    "first_run_file_remove" => crate::netd_compliance::remove_first_run_file(),
                    // G18: account changes, each guarded against locking anyone out.
                    "sudo_nopasswd_off" => crate::netd_compliance::sudo_nopasswd_off().await,
                    "default_passwords_lock" => crate::netd_compliance::lock_default_password_accounts().await,
                    // A scan and many restarts: minutes on a small board. The list is read again for the check.
                    "needrestart_restart" => crate::netd_compliance::in_background("needrestart_restart", async {
                        let r = crate::netd_tools::restart_all_listed().await;
                        let _ = crate::netd_tools::needrestart_status().await;
                        r
                    }),
                    // D102: package installs run in the background, one at a time; the rest are quick.
                    h @ ("fail2ban_on" | "auditd_on" | "needrestart_on" | "listbugs_on" | "pam_tmpdir_on") => {
                        let h = h.to_string();
                        crate::netd_compliance::in_background_as("hardening", &id, async move {
                            crate::netd_hardening::apply(&h).await.map(|m| json!({ "message": m }))
                        })
                    }
                    h if crate::netd_hardening::IDS.contains(&h) => crate::netd_hardening::apply(h).await.map(|m| json!({ "message": m })),
                    other => Err(anyhow::anyhow!("unknown fix '{other}'")),
                };
                if r.is_ok() {
                    self.event("info", format!("compliance fix applied: {id}")).await;
                }
                admin::respond(r)
            }
            NetdRequest::SetSudoNopasswd { name, on } => {
                let r = crate::netd_compliance::set_sudo_nopasswd(&name, on).await;
                if r.is_ok() {
                    self.event("info", format!("passwordless sudo {} for {name}", if on { "on" } else { "off" })).await;
                }
                admin::respond(r)
            }
            NetdRequest::CreateLinuxUser { name, password, sudo } => {
                admin::respond(admin::create_linux_user(&name, password.as_deref(), sudo).await)
            }
            NetdRequest::DeleteLinuxUser { name, remove_home } => admin::respond(admin::delete_linux_user(&name, remove_home).await),
            NetdRequest::SetLinuxPassword { name, password } => admin::respond(admin::set_linux_password(&name, &password).await),
            NetdRequest::SshKeys { user } => admin::respond(admin::ssh_keys(&user)),
            NetdRequest::AddSshKey { user, key } => admin::respond(admin::add_ssh_key(&user, &key)),
            NetdRequest::RemoveSshKey { user, fingerprint } => admin::respond(admin::remove_ssh_key(&user, &fingerprint).await),
            NetdRequest::SshKeygen { user, comment, authorize, key_type, passphrase } => {
                admin::respond(admin::ssh_keygen(&user, &comment, authorize, &key_type, &passphrase).await)
            }
            NetdRequest::SetSshSettings { password_auth, root_login } => {
                if let Some(to @ ("prohibit-password" | "no")) = root_login.as_deref()
                    && let Err(e) = crate::netd_compliance::root_login_allowed(password_auth, to).await
                {
                    return NetdResponse::err(e);
                }
                admin::respond(admin::set_ssh_settings(password_auth, root_login.as_deref()).await)
            }
            NetdRequest::SetClock { unix_ms, source } => {
                let r = crate::netd_time::set_clock(unix_ms, &source).await;
                if let Ok(v) = &r {
                    self.event(
                        "warn",
                        format!("system clock corrected by {:+.1} s (source: {source})", v["delta_ms"].as_f64().unwrap_or(0.0) / 1000.0),
                    )
                    .await;
                }
                admin::respond(r)
            }
            NetdRequest::ModuleSet { name, load, persist } => {
                use crate::modules as m;
                if !m::valid_name(&name) {
                    return NetdResponse::err("not a valid module name");
                }
                if !load && m::protected(&name) {
                    return NetdResponse::err(format!("{name} is needed by TapKVM and cannot be unloaded from here"));
                }
                let r = async {
                    if load {
                        cmd("modprobe", &["--", &name], 60).await?;
                    } else {
                        cmd("modprobe", &["-r", "--", &name], 60).await?;
                    }
                    if persist {
                        std::fs::create_dir_all("/etc/modules-load.d")?;
                        let tmp = format!("{}.tmp", m::PERSIST_FILE);
                        std::fs::write(&tmp, m::persist_text(&m::persisted(), &name, load))?;
                        std::fs::rename(&tmp, m::PERSIST_FILE)?;
                    }
                    anyhow::Ok(())
                }
                .await;
                match r {
                    Ok(()) => NetdResponse::ok(json!({ "name": name, "loaded": load })),
                    Err(e) => NetdResponse::err(e),
                }
            }
            NetdRequest::PackageUpdates { refresh } => package_updates(crate::modules::package_manager(), refresh).await,
            NetdRequest::SetJournal { on_sd, sync_minutes, max_mb } => {
                let text = crate::storage::journal_dropin(on_sd, sync_minutes, max_mb);
                let r = async {
                    // Already so: nothing to do (the server re-applies it at every start).
                    let dropin = &self.host.journal_dropin;
                    if std::fs::read_to_string(dropin).is_ok_and(|t| t == text) {
                        return anyhow::Ok(());
                    }
                    if let Some(d) = dropin.parent() {
                        std::fs::create_dir_all(d)?;
                    }
                    let tmp = format!("{}.tmp", dropin.display());
                    std::fs::write(&tmp, &text)?;
                    std::fs::rename(&tmp, dropin)?;
                    cmd("systemctl", &["restart", "systemd-journald"], 30).await?;
                    // Move what's in RAM to the card now (no-op when volatile).
                    if on_sd {
                        let _ = cmd("journalctl", &["--flush"], 30).await;
                    }
                    anyhow::Ok(())
                }
                .await;
                match r {
                    Ok(()) => {
                        self.event("info", format!("system log: {}", if on_sd { "kept on the system disk" } else { "kept in RAM" })).await;
                        NetdResponse::ok(json!({ "on_sd": on_sd }))
                    }
                    Err(e) => NetdResponse::err(e),
                }
            }
            NetdRequest::NtpRefresh { extra, sync } => {
                let extra: Vec<String> = extra.into_iter().filter(|s| crate::netd_time::valid_server(s)).take(10).collect();
                *self.ntp_extra.lock().await = extra.clone();
                admin::respond(crate::netd_time::refresh_ntp(self.iface(), &extra, sync).await)
            }
            NetdRequest::MediaSet { image, cdrom, read_only } => {
                let gadget = std::path::Path::new(crate::netd_kvm::GADGET_ROOT).join(crate::netd_kvm::GADGET);
                let dir = crate::kvm::media::dir(&self.cfg);
                // The name is checked here, as root, whatever the server checked.
                let r = match &image {
                    None => crate::netd_kvm::media_set(&gadget, None, false, true),
                    Some(name) => match crate::kvm::media::check_image(&dir, name, cdrom, read_only) {
                        Ok(file) => crate::netd_kvm::media_set(&gadget, Some((&file, name)), cdrom, read_only),
                        Err(e) => Err(anyhow::anyhow!(e)),
                    },
                };
                admin::respond(r.map(|_| serde_json::json!({ "inserted": image })))
            }
            NetdRequest::HidGadget { enable, mouse, speed, bus_powered, max_ma, media } => match crate::kvm::MouseMode::parse(&mouse) {
                None => NetdResponse::err("mouse must be absolute or relative"),
                Some(m) => {
                    let r = crate::netd_kvm::apply(enable, m, crate::netd_kvm::UsbOpts { speed, bus_powered, max_ma }, media).await;
                    match &r {
                        Ok(_) => {
                            self.event(
                                "info",
                                format!(
                                    "USB keyboard/mouse gadget {}",
                                    if enable { format!("ready ({mouse} mouse)") } else { "removed".into() }
                                ),
                            )
                            .await
                        }
                        Err(e) => self.event("warn", format!("USB keyboard/mouse gadget: {e:#}")).await,
                    }
                    admin::respond(r)
                }
            },
            NetdRequest::SerialGrant { port } => admin::respond(serial_grant(&port)),
            NetdRequest::GpioPulse { chip, line, active_low, ms } => {
                // Blocks for the length of the press: off the async threads.
                let r = tokio::task::spawn_blocking(move || crate::netd_gpio::pulse(&chip, line, active_low, ms)).await;
                admin::respond(r.unwrap_or_else(|e| Err(anyhow::anyhow!(e))))
            }
            NetdRequest::GpioList => admin::respond(crate::netd_gpio::list()),
            NetdRequest::GpioRead { chip, line, active_low, bias } => {
                admin::respond(crate::netd_gpio::read(&chip, line, active_low, &bias))
            }
            NetdRequest::FirewallApply { enabled, plan, confirm_secs } => {
                // Checked again here: the helper doesn't trust the server's validation.
                if let Some(e) = plan.auto.iter().chain(plan.custom.iter()).find_map(|r| crate::firewall::validate_rule(r).err()) {
                    return NetdResponse::err(format!("firewall rule refused: {e}"));
                }
                if plan.custom.len() > crate::firewall::MAX_CUSTOM || plan.auto.len() > 32 || confirm_secs > 600 {
                    return NetdResponse::err("firewall: too many rules");
                }
                let full = self.complete_plan(plan.clone()).await;
                let r = crate::netd_firewall::apply(enabled, plan, full, confirm_secs).await;
                if r.is_ok() {
                    let how = if confirm_secs > 0 { format!(" (kept if confirmed within {confirm_secs} s)") } else { String::new() };
                    self.event("info", format!("firewall {}{how}", if enabled { "rules applied" } else { "removed" })).await;
                }
                admin::respond(r)
            }
            NetdRequest::FirewallConfirm => admin::respond(crate::netd_firewall::confirm()),
            NetdRequest::UpdateGithubCheck { repo } => {
                admin::respond(crate::update_github::latest(&repo, &std::path::Path::new(crate::update::BASE).join("releases")).await)
            }
            NetdRequest::UpdateGithubInstall { repo, db_snapshot, allow_package_managed, reinstall } => {
                admin::respond(self.update_github(&repo, &db_snapshot, allow_package_managed, reinstall).await)
            }
            NetdRequest::Progress => NetdResponse::ok(match crate::progress::get() {
                Some((step, progress)) => serde_json::json!({ "step": step, "progress": progress }),
                None => serde_json::json!({}),
            }),
            NetdRequest::UpdateStatus => {
                {
                    let mut v = crate::netd_tools::host::spawn_blocking(crate::update::status).await.unwrap_or_default();
                    // For the scheduled restart: work that a restart would cut off.
                    v["work"] = serde_json::json!(crate::netd_compliance::work_now());
                    NetdResponse::ok(v)
                }
            }
            NetdRequest::UpdateRollback => {
                let db = self.cfg.db_path();
                let r = crate::netd_tools::host::spawn_blocking(move || crate::update::rollback_for_server(&db)).await;
                match r {
                    Ok(Ok(s)) => {
                        self.event("warn", format!("going back to the previous release {}", s.to)).await;
                        NetdResponse::ok(serde_json::to_value(s).unwrap_or_default())
                    }
                    Ok(Err(e)) => NetdResponse::err(format!("{e:#}")),
                    Err(e) => NetdResponse::err(e.to_string()),
                }
            }
            NetdRequest::FirewallStatus => {
                // The server asks every few minutes: the moment to notice that
                // sshd's port or the hotspot interface changed (gap G9).
                if let Some(now) = crate::netd_firewall::settled() {
                    let full = self.complete_plan(now.wanted.clone()).await;
                    if crate::netd_firewall::needs_refresh(&now, &full) {
                        let (old, new) = (now.full.ssh_port, full.ssh_port);
                        match crate::netd_firewall::apply(true, now.wanted.clone(), full, 0).await {
                            Ok(_) => {
                                self.event("info", format!("firewall updated: SSH port {old} -> {new} or hotspot interface changed")).await
                            }
                            Err(e) => self.event("warn", format!("firewall could not follow an SSH port or hotspot change: {e}")).await,
                        }
                    }
                }
                admin::respond(crate::netd_firewall::status().await)
            }
            NetdRequest::BackupToDir { db_snapshot, dir, keep, kind } => {
                admin::respond(admin::create_backup(&db_snapshot, &dir, &kind, keep, &self.cfg.server.data_dir).await)
            }
            NetdRequest::BackupList { dir } => admin::respond(admin::list_backups(&dir, &self.cfg.server.data_dir).await),
            NetdRequest::BackupDelete { dir, name } => admin::respond(admin::delete_backup(&dir, &name, &self.cfg.server.data_dir).await),
            NetdRequest::BackupRestoreFile { dir, name, passphrase } => admin::respond(
                admin::restore_from_list(&dir, &name, passphrase, &self.cfg.server.data_dir, &self.cfg.network.wifi_iface).await,
            ),
            NetdRequest::RestoreApply { token, identity } => {
                admin::respond(admin::restore::apply(&token, &identity, &self.cfg.server.data_dir, &self.cfg.network.wifi_iface).await)
            }
            NetdRequest::BackupRecovery { passphrase } => admin::respond(admin::backup_recovery(passphrase).await),
            NetdRequest::ListDir { path } => admin::respond(admin::list_dir(&path)),
            NetdRequest::Mkdir { path } => admin::respond(admin::mkdir(&path)),
            NetdRequest::Rename { from, to } => admin::respond(admin::rename(&from, &to)),
            NetdRequest::Delete { path, recursive } => admin::respond(admin::delete(&path, recursive)),
            NetdRequest::Download { .. }
            | NetdRequest::FileView { .. }
            | NetdRequest::Terminal { .. }
            | NetdRequest::Upload { .. }
            | NetdRequest::BackupFetch { .. }
            | NetdRequest::Restore { .. }
            | NetdRequest::BackupUpload { .. }
            | NetdRequest::Diagnostics { .. }
            | NetdRequest::UpdateApply { .. } => NetdResponse::err("streaming request on the wrong path"),
        }
    }
}

impl Netd {
    /// Restart the device after the answer has gone out.
    async fn reboot(self: &Arc<Self>, args: &'static [&'static str]) -> NetdResponse {
        self.event("warn", "reboot requested by admin".into()).await;
        let me = self.clone();
        nm::spawn(async move {
            me.pause(Duration::from_secs(1)).await;
            me.save_before_reboot("reboot").await;
            let _ = cmd("systemctl", args, 10).await;
        });
        NetdResponse::ok(json!({}))
    }
}

/// An answer of one of the types in `system_updates.rs`.
fn typed(v: impl serde::Serialize) -> NetdResponse {
    match serde_json::to_value(v) {
        Ok(v) => NetdResponse::ok(v),
        Err(e) => NetdResponse::err(e.to_string()),
    }
}

/// Pending package updates from the package manager `pm` (`apt`, `dnf`,
/// `pacman`; anything else has none to report), with fresh lists first
/// if `refresh`. While other package work runs, the lists stay as they are and
/// the answer has `refreshed: false` (D197).
pub(super) async fn package_updates(pm: &str, refresh: bool) -> NetdResponse {
    use crate::netctl::{PACKAGE_LISTS_SECS, PACKAGE_QUERY_SECS};
    let one = refresh.then(|| crate::netd_packages::claim("a package check").ok()).flatten();
    if one.is_some() {
        // Fresh lists, so the count is today's (pacman: no partial
        // sync, its list stays as the last full upgrade left it).
        let r = match pm {
            "apt" => cmd("apt-get", &["-q", "update"], PACKAGE_LISTS_SECS).await.map(|_| ()),
            "dnf" => cmd("sh", &["-c", &format!("{} -q makecache", crate::modules::dnf_program())], PACKAGE_LISTS_SECS).await.map(|_| ()),
            _ => Ok(()),
        };
        if let Err(e) = r {
            return NetdResponse::err(format!("refreshing the package lists failed: {e}"));
        }
    }
    let out = match pm {
        "apt" => cmd("apt", &["list", "--upgradable"], PACKAGE_QUERY_SECS).await,
        // check-update exits 100 when there are updates: read stdout either way.
        "dnf" => {
            cmd("sh", &["-c", &format!("{} -q check-update --cacheonly; true", crate::modules::dnf_program())], PACKAGE_QUERY_SECS).await
        }
        "pacman" => cmd("sh", &["-c", "pacman -Qu; true"], PACKAGE_QUERY_SECS).await,
        _ => Ok(String::new()),
    };
    match out {
        Ok(o) => {
            let list: Vec<_> = crate::modules::parse_updates(pm, &o).into_iter().map(|(n, v)| json!({ "name": n, "version": v })).collect();
            NetdResponse::ok(json!({ "pm": pm, "updates": list, "refreshed": one.is_some() }))
        }
        Err(e) => NetdResponse::err(e),
    }
}

/// A network name: 1–32 bytes (UTF-8; an accented letter counts 2).
pub(crate) fn bad_ssid(s: &str) -> bool {
    s.is_empty() || s.len() > 32
}

/// A WPA password: 8–63 bytes; empty is an open network where `optional`.
pub(crate) fn bad_psk(p: &str, optional: bool) -> bool {
    !(optional && p.is_empty()) && !(HOTSPOT_PASS_LEN.0..=HOTSPOT_PASS_LEN.1).contains(&p.len())
}

/// Checks of a request's own arguments, which need nothing from the machine.
fn bad_arguments(req: &NetdRequest) -> Option<&'static str> {
    match req {
        NetdRequest::Connect { ssid, .. } if bad_ssid(ssid) => Some("invalid SSID (1–32 bytes)"),
        NetdRequest::Connect { password: Some(p), .. } if bad_psk(p, true) => Some("Wi-Fi passwords are 8–63 bytes"),
        NetdRequest::SetHotspot { password: Some(p), .. } if bad_psk(p, false) => Some("hotspot password must be 8–63 bytes"),
        NetdRequest::SetHotspot { ssid: Some(s), .. } if bad_ssid(s) => Some("invalid hotspot SSID (1–32 bytes)"),
        _ => None,
    }
}

#[cfg(test)]
mod wifi_limit_tests {
    /// The same case table as the page's (tests/js.rs `WIFI_CASES`).
    #[test]
    fn the_helper_counts_bytes_like_the_page() {
        for (kind, v, ok) in crate::tests::js::WIFI_CASES {
            let bad = match *kind {
                "ssid" => super::bad_ssid(v),
                "psk" => super::bad_psk(v, true),
                _ => super::bad_psk(v, false),
            };
            assert_eq!(!bad, *ok, "{kind} {v:?}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netd_tools::host::script::{Script, machine, put};
    use crate::netd_tools::host::with;

    async fn until(what: &str, done: impl Fn() -> bool) {
        for _ in 0..500 {
            if done() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("timed out waiting for {what}");
    }

    fn fix(id: &str) -> NetdRequest {
        NetdRequest::ComplianceFix { id: id.into() }
    }

    /// A package fix is busy, and fails, under its own name: Security checks
    /// matches both by the ID of the fix. One package run at a time.
    #[tokio::test]
    async fn a_package_fix_reports_under_its_own_id() {
        let (hold, wait) = std::sync::mpsc::channel::<()>();
        let wait = std::sync::Mutex::new(wait);
        let s = Script::new().on("dpkg-query", Err("no")).on_fn("apt-get", move |_| {
            let _ = wait.lock().unwrap().recv_timeout(Duration::from_secs(10));
            Err("no network".into())
        });
        let (fk, _, root) = machine("handle-pkg-fix", s);
        let n = Arc::new(Netd::new(Config::default()));
        with(fk, async {
            let r = n.clone().serve(fix("auditd_on")).await;
            assert_eq!(r.data["started"], true, "{:?}", r.error);
            let busy = crate::netd_compliance::work_now();
            assert!(busy.contains(&"auditd_on".to_string()), "{busy:?}");
            assert!(root.join("run/tapkvm-netd/busy/hardening").exists(), "the tool pages look for this marker");
            let r = n.clone().serve(fix("fail2ban_on")).await;
            assert!(r.error.unwrap_or_default().contains("already running"));
            hold.send(()).unwrap();
            until("the fix", || !root.join("run/tapkvm-netd/busy/hardening").exists()).await;
        })
        .await;
        let r = std::fs::read_to_string(root.join("run/tapkvm-netd/fix-results/auditd_on")).unwrap();
        assert!(r.contains("no network"), "{r}");
    }

    /// Restarting services can outlast a request on a small board: it runs in
    /// the background, and the list is read again when it ends.
    #[tokio::test]
    async fn the_restart_fix_answers_at_once_and_reads_the_list_again() {
        let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (d1, d2) = (done.clone(), done);
        let s = Script::new()
            .on("dpkg-query", Ok("install ok installed"))
            .on_fn("needrestart", move |_| {
                let all = d1.load(std::sync::atomic::Ordering::SeqCst);
                Ok(if all { "NEEDRESTART-KSTA: 1\n" } else { "NEEDRESTART-SVC: cron.service\n" }.into())
            })
            .on_fn("systemctl restart cron.service", move |_| {
                d2.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(String::new())
            });
        let (fk, _, root) = machine("handle-nr-fix", s);
        let n = Arc::new(Netd::new(Config::default()));
        with(fk, async {
            let r = n.clone().serve(fix("needrestart_restart")).await;
            assert_eq!(r.data["started"], true, "{:?} {:?}", r.data, r.error);
            until("the restarts", || root.join("run/tapkvm-netd/fix-results/needrestart_restart").exists()).await;
            assert_eq!(crate::netd_tools::needrestart_cached()["services"], json!([]), "the check is current");
        })
        .await;
    }

    /// The guard stands before the change, for the Fix and for the SSH page.
    #[tokio::test]
    async fn root_keys_only_is_refused_without_another_way_in() {
        let (fk, _, root) =
            machine("handle-root-keys", Script::new().on("sshd -T", Ok("permitrootlogin yes\npasswordauthentication yes\n")));
        put(&root, "/etc/passwd", &format!("root:x:0:0::{}:/bin/bash\n", root.display()));
        let n = Arc::new(Netd::new(Config::default()));
        for to in ["prohibit-password", "no"] {
            let r =
                with(fk.clone(), n.clone().serve(NetdRequest::SetSshSettings { password_auth: None, root_login: Some(to.into()) })).await;
            assert!(r.error.unwrap_or_default().contains("no other account can sign in"), "{to}");
        }
    }
}
