//! Home Assistant status card over MQTT discovery (D43).
//!
//! Publishes one "TapKVM" device with sensors (HDMI input, resolution, viewers,
//! temperature, power, Wi-Fi, audio, recording) and, only if the admin
//! allows control, a recording switch and an "HDMI rescan" button.
//!
//! Topics (`<id>` is a random node id kept in the DB, so Home Assistant keeps
//! the same device across restarts and certificate changes):
//! * `<prefix>/<component>/<id>/<object>/config`: discovery (retained)
//! * `tapkvm/<id>/availability`: `online` / `offline` (retained, last will)
//! * `tapkvm/<id>/state`: JSON state (retained), every 30 s and on changes
//! * `tapkvm/<id>/recording/set` (`ON`/`OFF`), `tapkvm/<id>/rescan/press`: commands
//!
//! Commands are refused unless "Allow control from Home Assistant" is on, and
//! every accepted command is written to the audit trail as `homeassistant`.

use crate::app::{App, SupervisorCmd};
use crate::ha::HaSettings;
use crate::mqtt::{self, Packet, Will};
use serde_json::{Value, json};
use std::sync::Arc;
use std::time::Duration;
use tapkvm_proto::{AudioState, InputState};
use tokio::sync::mpsc;
use tracing::{info, warn};

const STATE_EVERY: Duration = Duration::from_secs(30);
const KEEPALIVE_S: u16 = 60;

/// Stable node id (`tapkvm_` + 10 hex chars), created on first use.
pub fn node_id(app: &App) -> String {
    if let Some(id) = app.db.setting("ha.node_id").ok().flatten().filter(|s| !s.is_empty()) {
        return id;
    }
    let id = format!("tapkvm_{}", hex::encode(rand::random::<[u8; 5]>()));
    let _ = app.db.set_setting("ha.node_id", &id);
    id
}

pub struct Topics {
    pub availability: String,
    pub state: String,
    pub rec_set: String,
    pub rescan: String,
    /// G26: the source's power, only when control is allowed.
    pub power_wake: String,
    pub power_press: String,
}

impl Topics {
    pub fn new(id: &str) -> Self {
        let base = format!("tapkvm/{id}");
        Self {
            availability: format!("{base}/availability"),
            state: format!("{base}/state"),
            rec_set: format!("{base}/recording/set"),
            rescan: format!("{base}/rescan/press"),
            power_wake: format!("{base}/power_wake/press"),
            power_press: format!("{base}/power_button/press"),
        }
    }
}

/// Discovery messages: `(topic, payload)`. An empty payload deletes an entity
/// (used for the controls when control is not allowed).
pub fn discovery(prefix: &str, id: &str, server_name: &str, version: &str, web_url: &str, allow_control: bool) -> Vec<(String, String)> {
    let t = Topics::new(id);
    let device = json!({
        "identifiers": [id],
        "name": format!("TapKVM {server_name}"),
        "manufacturer": "TapKVM",
        "model": "HDMI streamer",
        "sw_version": version,
        "configuration_url": web_url,
    });
    let base = |name: &str, object: &str| {
        json!({
            "name": name,
            "unique_id": format!("{id}_{object}"),
            "object_id": format!("tapkvm_{object}"),
            "device": device,
            "availability_topic": t.availability,
            "state_topic": t.state,
        })
    };
    let mut out = vec![];
    let mut add = |component: &str, object: &str, v: Value| {
        out.push((format!("{prefix}/{component}/{id}/{object}/config"), v.to_string()));
    };
    let with = |mut v: Value, extra: Value| {
        if let (Some(m), Some(e)) = (v.as_object_mut(), extra.as_object()) {
            for (k, x) in e {
                m.insert(k.clone(), x.clone());
            }
        }
        v
    };
    add(
        "sensor",
        "hdmi_input",
        with(base("HDMI input", "hdmi_input"), json!({"value_template": "{{ value_json.input }}", "icon": "mdi:video-input-hdmi"})),
    );
    add(
        "binary_sensor",
        "hdmi_signal",
        with(
            base("HDMI signal", "hdmi_signal"),
            json!({"value_template": "{{ 'ON' if value_json.signal else 'OFF' }}", "icon": "mdi:video-input-hdmi"}),
        ),
    );
    add(
        "sensor",
        "resolution",
        with(base("Resolution", "resolution"), json!({"value_template": "{{ value_json.resolution }}", "icon": "mdi:monitor"})),
    );
    add(
        "sensor",
        "viewers",
        with(
            base("Watching now", "viewers"),
            json!({"value_template": "{{ value_json.viewers }}", "state_class": "measurement", "icon": "mdi:eye"}),
        ),
    );
    add("sensor", "audio", with(base("Audio", "audio"), json!({"value_template": "{{ value_json.audio }}", "icon": "mdi:volume-high"})));
    add(
        "sensor",
        "temperature",
        with(
            base("Temperature", "temperature"),
            json!({"value_template": "{{ value_json.temperature }}", "device_class": "temperature", "unit_of_measurement": "°C",
                   "state_class": "measurement", "entity_category": "diagnostic"}),
        ),
    );
    add(
        "binary_sensor",
        "power_problem",
        with(
            base("Power problem", "power_problem"),
            json!({"value_template": "{{ 'ON' if value_json.power_problem else 'OFF' }}", "device_class": "problem", "entity_category": "diagnostic"}),
        ),
    );
    add(
        "sensor",
        "wifi_signal",
        with(
            base("Wi-Fi signal", "wifi_signal"),
            json!({"value_template": "{{ value_json.wifi_dbm }}", "device_class": "signal_strength", "unit_of_measurement": "dBm",
                   "state_class": "measurement", "entity_category": "diagnostic"}),
        ),
    );
    // G26: the source's power by its LED (Settings → Power); unknown when no LED is wired.
    add(
        "binary_sensor",
        "source_power",
        with(
            base("Source power", "source_power"),
            json!({"value_template": "{{ none if value_json.source_power is none else ('ON' if value_json.source_power else 'OFF') }}",
                   "device_class": "power"}),
        ),
    );
    let rec_tpl = "{{ 'ON' if value_json.recording else 'OFF' }}";
    if allow_control {
        add(
            "switch",
            "recording",
            with(base("Recording", "recording"), json!({"value_template": rec_tpl, "command_topic": t.rec_set, "icon": "mdi:record-rec"})),
        );
        add(
            "button",
            "rescan",
            with(base("Rescan HDMI input", "rescan"), json!({"command_topic": t.rescan, "payload_press": "PRESS", "icon": "mdi:refresh"})),
        );
        // Wake and a short press only: force-off and reset stay in the admin page.
        add(
            "button",
            "power_wake",
            with(base("Wake source", "power_wake"), json!({"command_topic": t.power_wake, "payload_press": "PRESS", "icon": "mdi:power"})),
        );
        add(
            "button",
            "power_button",
            with(
                base("Source power button", "power_button"),
                json!({"command_topic": t.power_press, "payload_press": "PRESS", "icon": "mdi:power-standby"}),
            ),
        );
        out.push((format!("{prefix}/binary_sensor/{id}/recording/config"), String::new()));
    } else {
        add(
            "binary_sensor",
            "recording",
            with(base("Recording", "recording"), json!({"value_template": rec_tpl, "icon": "mdi:record-rec"})),
        );
        out.push((format!("{prefix}/switch/{id}/recording/config"), String::new()));
        out.push((format!("{prefix}/button/{id}/rescan/config"), String::new()));
        out.push((format!("{prefix}/button/{id}/power_wake/config"), String::new()));
        out.push((format!("{prefix}/button/{id}/power_button/config"), String::new()));
    }
    // Objects without a state topic: drop the inherited key.
    for (topic, payload) in out.iter_mut() {
        if topic.contains("/button/")
            && !payload.is_empty()
            && let Ok(mut v) = serde_json::from_str::<Value>(payload)
            && let Some(o) = v.as_object_mut()
        {
            o.remove("state_topic");
            *payload = v.to_string();
        }
    }
    out
}

/// "Power problem" in Home Assistant, from the decoded power flags.
fn power_problem(flags: &[String]) -> bool {
    !crate::monitor::current_power_flags(flags).is_empty()
}

/// The JSON document behind every sensor.
pub async fn state(app: &App) -> Value {
    let st = app.hub.status();
    let vc = app.hub.video_config();
    let signal = st.input == InputState::Locked || st.input == InputState::Unstable;
    let input = match st.input {
        InputState::Locked => "Signal locked".to_string(),
        InputState::Unstable => "Signal unstable".to_string(),
        InputState::Starting => "Starting".to_string(),
        InputState::Lost => st.hint.clone().map(|h| format!("No picture: {h}")).unwrap_or_else(|| "No signal".to_string()),
    };
    let resolution = if signal { vc.as_ref().map(|v| format!("{}×{} @ {} fps", v.width, v.height, v.fps)) } else { None };
    let audio = match st.audio {
        AudioState::Active => "On",
        AudioState::Paused => "Source sends no audio",
        AudioState::Unavailable => "No audio",
        AudioState::Disabled => "Turned off",
    };
    let sys = crate::sysinfo::collect(&app.cfg.network.wifi_iface).await;
    json!({
        "signal": signal,
        "input": input,
        "resolution": resolution.unwrap_or_else(|| "–".into()),
        "viewers": app.hub.viewer_count(),
        "audio": audio,
        "temperature": sys.temp_c.map(|t| (t * 10.0).round() / 10.0),
        "power_problem": power_problem(&sys.throttled_flags),
        "power_flags": sys.throttled_flags,
        "wifi_dbm": sys.wifi_signal_dbm,
        "recording": app.recorder.status.lock().unwrap().active,
        "source_power": crate::power::led(app).await,
    })
}

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    RecordingOn,
    RecordingOff,
    Rescan,
    PowerWake,
    PowerPress,
}

pub fn command(t: &Topics, topic: &str, payload: &[u8]) -> Option<Command> {
    let p = std::str::from_utf8(payload).ok()?.trim();
    if topic == t.rec_set {
        match p {
            "ON" => Some(Command::RecordingOn),
            "OFF" => Some(Command::RecordingOff),
            _ => None,
        }
    } else if topic == t.rescan && p == "PRESS" {
        Some(Command::Rescan)
    } else if topic == t.power_wake && p == "PRESS" {
        Some(Command::PowerWake)
    } else if topic == t.power_press && p == "PRESS" {
        Some(Command::PowerPress)
    } else {
        None
    }
}

async fn execute(app: &Arc<App>, cmd: Command, allow: bool, broker: &str) -> Result<String, String> {
    let actor = "homeassistant";
    if !allow {
        // Logged once per window, not per message (review A1: a broker could flood it).
        if app.login_ip.first_refusal(&format!("mqtt-refused:{broker}")) {
            crate::api::audit(app, actor, broker, &format!("ha.{cmd:?}").to_lowercase(), "", "refused: control not allowed");
        }
        return Err("control from Home Assistant is not allowed (Settings → Integrations → Home Assistant)".into());
    }
    let (action, target, res) = match cmd {
        Command::RecordingOn => {
            let dir = crate::api::ops::recording_dir(app);
            let r = if app.hub.video_config().is_none() {
                Err("no video yet".to_string())
            } else {
                app.recorder.set_ram_limit(0); // the default cap: no risk accepted from here
                crate::recording::start(app, dir.clone(), None, 30)
            };
            ("recording.start", dir.to_string_lossy().into_owned(), r)
        }
        Command::RecordingOff => {
            app.recorder.stop();
            ("recording.stop", String::new(), Ok(()))
        }
        Command::Rescan => {
            let r = app.sup_tx.send(SupervisorCmd::Rescan).await.map_err(|e| e.to_string());
            ("input.rescan", String::new(), r)
        }
        Command::PowerWake | Command::PowerPress => {
            let a = if cmd == Command::PowerWake { crate::power::Action::Wake } else { crate::power::Action::Press };
            let r = crate::power::act(app, a).await;
            let target = r.clone().unwrap_or_default();
            (if a == crate::power::Action::Wake { "power.wake" } else { "power.press" }, target, r.map(|_| ()))
        }
    };
    crate::api::audit(
        app,
        actor,
        broker,
        action,
        &target,
        match &res {
            Ok(()) => "ok",
            Err(e) => e,
        },
    );
    res.map(|_| action.to_string())
}

async fn send(wr: &mut tokio::net::tcp::OwnedWriteHalf, b: Vec<u8>) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;
    tokio::time::timeout(Duration::from_secs(10), wr.write_all(&b))
        .await
        .map_err(|_| "send timed out".to_string())?
        .map_err(|e| e.to_string())
}

fn set_status(app: &App, f: impl FnOnce(&mut crate::ha::MqttStatus)) {
    f(&mut app.ha.mqtt.lock().unwrap());
}

/// Task: keep a broker connection while MQTT is on; follow settings changes.
pub async fn run(app: Arc<App>) {
    let mut backoff = Duration::from_secs(5);
    let mut moved = app.addresses.moved.subscribe();
    loop {
        let s = HaSettings::load(&app);
        if !s.mqtt_enabled || s.mqtt_host.is_empty() {
            set_status(&app, |m| *m = Default::default());
            let _ = tokio::time::timeout(Duration::from_secs(10), app.ha.changed.notified()).await;
            continue;
        }
        let broker = format!("{}:{}", s.mqtt_host, s.mqtt_port);
        match session(&app, &s, &mut moved).await {
            Ok(why) => {
                info!("Home Assistant MQTT: {why}");
                backoff = Duration::from_secs(5);
                set_status(&app, |m| {
                    m.connected = false;
                    m.error = None;
                });
            }
            Err(e) => {
                warn!("Home Assistant MQTT ({broker}): {e}. Trying again in {}s", backoff.as_secs());
                set_status(&app, |m| {
                    m.connected = false;
                    m.broker = Some(broker.clone());
                    m.error = Some(e);
                });
                backoff = tokio::select! {
                    _ = tokio::time::sleep(backoff) => (backoff * 2).min(Duration::from_secs(120)),
                    _ = app.ha.changed.notified() => (backoff * 2).min(Duration::from_secs(120)),
                    _ = moved.changed() => Duration::from_secs(5),
                };
            }
        }
    }
}

/// One connection. `Ok(reason)` when it ended on purpose (settings changed, or the box
/// has another address: `moved`, D192).
async fn session(app: &Arc<App>, s: &HaSettings, moved: &mut tokio::sync::watch::Receiver<u64>) -> Result<String, String> {
    moved.mark_unchanged(); // a change before the connection does not matter
    let id = node_id(app);
    let t = Topics::new(&id);
    let broker = format!("{}:{}", s.mqtt_host, s.mqtt_port);
    let will = Will { topic: &t.availability, payload: b"offline", retain: true };
    let conn = mqtt::connect(&id, &s.mqtt_user, &s.mqtt_password, KEEPALIVE_S, Some(&will));
    let client = mqtt::Client::connect(&s.mqtt_host, s.mqtt_port, &conn).await?;
    let (mut rd, mut wr) = client.into_split();

    // Reader task → channel, so the select loop never cancels a half-read packet.
    let (ptx, mut prx) = mpsc::channel::<Result<(u8, Vec<u8>), String>>(16);
    let reader = tokio::spawn(async move {
        loop {
            let r = mqtt::read_raw(&mut rd).await;
            let end = r.is_err();
            if ptx.send(r).await.is_err() || end {
                break;
            }
        }
    });
    struct Abort(tokio::task::JoinHandle<()>);
    impl Drop for Abort {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let _reader = Abort(reader);

    let web_url = format!("https://{}", crate::localname::fqdn(&app.server_name()));
    for (topic, payload) in discovery(&s.mqtt_prefix, &id, &app.server_name(), env!("CARGO_PKG_VERSION"), &web_url, s.allow_control) {
        send(&mut wr, mqtt::publish(&topic, payload.as_bytes(), true)).await?;
    }
    send(&mut wr, mqtt::subscribe(1, &[&t.rec_set, &t.rescan, &t.power_wake, &t.power_press])).await?;
    send(&mut wr, mqtt::publish(&t.availability, b"online", true)).await?;
    send(&mut wr, mqtt::publish(&t.state, state(app).await.to_string().as_bytes(), true)).await?;
    info!("Home Assistant MQTT: connected to {broker} as {id}");
    set_status(app, |m| {
        *m = crate::ha::MqttStatus { connected: true, broker: Some(broker.clone()), error: None, last_publish: Some(crate::db::unix_now()) }
    });

    let mut tick = tokio::time::interval(STATE_EVERY);
    tick.tick().await;
    // The first tick is at once: it finds a change made during the sign-in.
    let mut ping = tokio::time::interval(Duration::from_secs(KEEPALIVE_S as u64 / 2));
    let mut ctl = app.hub.subscribe_control();
    let mut last_heard = std::time::Instant::now();
    let mut dirty = false;
    let mut debounce = tokio::time::interval(Duration::from_secs(2));
    loop {
        let mut settings_due = false;
        tokio::select! {
            p = prx.recv() => {
                let (first, body) = p.ok_or("reader stopped")??;
                last_heard = std::time::Instant::now();
                if let Packet::Publish { topic, payload, .. } = mqtt::parse(first, &body)?
                    && let Some(cmd) = command(&t, &topic, &payload)
                {
                    // Read now: turning "allow control" off must hold at once.
                    let allow = crate::ha::HaSettings::load(app).allow_control;
                    match execute(app, cmd, allow, &broker).await {
                        Ok(a) => info!("Home Assistant command: {a}"),
                        Err(e) => warn!("Home Assistant command refused: {e}"),
                    }
                    dirty = true;
                }
            }
            c = ctl.recv() => {
                match c {
                    Ok(tapkvm_proto::Control::Status { .. }) | Ok(tapkvm_proto::Control::Config { .. }) | Err(_) => dirty = true,
                    _ => {}
                }
            }
            _ = debounce.tick() => {
                if dirty {
                    dirty = false;
                    send(&mut wr, mqtt::publish(&t.state, state(app).await.to_string().as_bytes(), true)).await?;
                    set_status(app, |m| m.last_publish = Some(crate::db::unix_now()));
                }
            }
            _ = tick.tick() => dirty = true,
            _ = ping.tick() => {
                if last_heard.elapsed() > Duration::from_secs(KEEPALIVE_S as u64 * 3 / 2) {
                    return Err("broker stopped answering".into());
                }
                send(&mut wr, mqtt::PINGREQ.to_vec()).await?;
                // `changed` wakes only a task that waits for it at that moment.
                settings_due = true;
            }
            _ = app.ha.changed.notified() => settings_due = true,
            _ = moved.changed() => return Ok("the network address changed: reconnecting".into()),
        }
        if settings_due && HaSettings::load(app) != *s {
            let new = HaSettings::load(app);
            // Off, or another place: this broker keeps the retained messages for
            // ever, and Home Assistant a dead device. An empty one deletes them.
            let leaves =
                !new.mqtt_enabled || (&new.mqtt_host, new.mqtt_port, &new.mqtt_prefix) != (&s.mqtt_host, s.mqtt_port, &s.mqtt_prefix);
            if leaves {
                let ours = discovery(&s.mqtt_prefix, &id, "", "", "", s.allow_control).into_iter().map(|(topic, _)| topic);
                for topic in ours.chain([t.state.clone()]) {
                    let _ = send(&mut wr, mqtt::publish(&topic, b"", true)).await;
                }
            }
            let _ = send(&mut wr, mqtt::publish(&t.availability, b"offline", true)).await;
            if leaves {
                // After the last word, which who listens now still gets.
                let _ = send(&mut wr, mqtt::publish(&t.availability, b"", true)).await;
            }
            let _ = send(&mut wr, mqtt::DISCONNECT.to_vec()).await;
            // The broker closes the connection. If this side closes first, an
            // answer on its way can make the broker lose what it did not read yet.
            let _ = tokio::io::AsyncWriteExt::shutdown(&mut wr).await;
            let _ = tokio::time::timeout(Duration::from_secs(2), async { while let Some(Ok(_)) = prx.recv().await {} }).await;
            return Ok("settings changed: reconnecting".into());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_with_and_without_control() {
        let d = discovery("homeassistant", "tapkvm_ab", "tapkvm", "0.1.0", "https://tapkvm.local", false);
        let topics: Vec<&str> = d.iter().map(|(t, _)| t.as_str()).collect();
        assert!(topics.contains(&"homeassistant/sensor/tapkvm_ab/hdmi_input/config"));
        assert!(topics.contains(&"homeassistant/binary_sensor/tapkvm_ab/recording/config"));
        // Controls are deleted (empty retained payload) when not allowed.
        assert!(d.iter().any(|(t, p)| t == "homeassistant/switch/tapkvm_ab/recording/config" && p.is_empty()));
        assert!(d.iter().any(|(t, p)| t == "homeassistant/button/tapkvm_ab/rescan/config" && p.is_empty()));
        assert!(
            d.iter().any(|(t, p)| t == "homeassistant/button/tapkvm_ab/power_wake/config" && p.is_empty()),
            "no power buttons without control"
        );
        let pw: Value = serde_json::from_str(&d.iter().find(|(t, _)| t.contains("/source_power/")).unwrap().1).unwrap();
        assert_eq!(pw["device_class"], "power", "the power state is shown either way");
        let temp: Value = serde_json::from_str(&d.iter().find(|(t, _)| t.contains("/temperature/")).unwrap().1).unwrap();
        assert_eq!(temp["device_class"], "temperature");
        assert_eq!(temp["unique_id"], "tapkvm_ab_temperature");
        assert_eq!(temp["device"]["identifiers"][0], "tapkvm_ab");
        assert_eq!(temp["availability_topic"], "tapkvm/tapkvm_ab/availability");

        let d = discovery("ha", "tapkvm_ab", "tapkvm", "0.1.0", "https://tapkvm.local", true);
        let sw: Value = serde_json::from_str(&d.iter().find(|(t, _)| t == "ha/switch/tapkvm_ab/recording/config").unwrap().1).unwrap();
        assert_eq!(sw["command_topic"], "tapkvm/tapkvm_ab/recording/set");
        let btn: Value = serde_json::from_str(&d.iter().find(|(t, _)| t == "ha/button/tapkvm_ab/rescan/config").unwrap().1).unwrap();
        assert!(btn.get("state_topic").is_none(), "buttons have no state");
        let wake: Value = serde_json::from_str(&d.iter().find(|(t, _)| t == "ha/button/tapkvm_ab/power_wake/config").unwrap().1).unwrap();
        assert_eq!(wake["command_topic"], "tapkvm/tapkvm_ab/power_wake/press");
        assert!(!d.iter().any(|(t, _)| t.contains("force_off") || t.contains("/reset/")), "disruptive actions stay in the admin page");
        assert!(d.iter().any(|(t, p)| t == "ha/binary_sensor/tapkvm_ab/recording/config" && p.is_empty()));
        // Every non-empty payload is valid JSON.
        for (_, p) in d.iter().filter(|(_, p)| !p.is_empty()) {
            serde_json::from_str::<Value>(p).unwrap();
        }
    }

    /// The firmware also reports what happened since the start: not a problem now.
    #[test]
    fn a_past_power_dip_is_not_a_power_problem() {
        let f = crate::sysinfo::decode_throttled;
        assert!(power_problem(&f(0x50005)), "under-voltage now");
        assert!(!power_problem(&f(0x50000)), "{:?}", f(0x50000));
        assert!(!power_problem(&f(0)));
    }

    #[test]
    fn commands_parse_only_known_payloads() {
        let t = Topics::new("tapkvm_ab");
        assert_eq!(command(&t, "tapkvm/tapkvm_ab/recording/set", b"ON"), Some(Command::RecordingOn));
        assert_eq!(command(&t, "tapkvm/tapkvm_ab/recording/set", b"OFF\n"), Some(Command::RecordingOff));
        assert_eq!(command(&t, "tapkvm/tapkvm_ab/recording/set", b"maybe"), None);
        assert_eq!(command(&t, "tapkvm/tapkvm_ab/rescan/press", b"PRESS"), Some(Command::Rescan));
        assert_eq!(command(&t, "tapkvm/other/rescan/press", b"PRESS"), None);
        assert_eq!(command(&t, "tapkvm/tapkvm_ab/power_wake/press", b"PRESS"), Some(Command::PowerWake));
        assert_eq!(command(&t, "tapkvm/tapkvm_ab/power_button/press", b"PRESS"), Some(Command::PowerPress));
        assert_eq!(command(&t, "tapkvm/tapkvm_ab/power_button/press", b"HOLD"), None);
    }
}
