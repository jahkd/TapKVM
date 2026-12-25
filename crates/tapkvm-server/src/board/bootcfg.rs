//! Boot settings from a board profile's `[install]` (audit C2): device-tree
//! overlays and GPU memory, written into the file the board's boot loader
//! reads. One pure text transform per method, so each is golden-tested; the
//! installer (`scripts/install/30-boot-config.sh`) runs
//! `tapkvm-server board boot-config --apply`.
//!
//! Every writer is idempotent (a second run changes nothing) and keeps every
//! line it does not own, in place (the same rule as authorized_keys).
//!
//! * `rpi-config-txt`: `dtoverlay=` lines in Raspberry Pi's `config.txt`,
//!   after an `[all]` section when the file ends in a model filter such as
//!   `[pi4]`; `gpu_mem=` when the file has none; `vc4-kms-v3d` gets
//!   `cma-128` (1080p capture buffers). The USB device-mode overlay (`dwc2`)
//!   goes under the filter of its model (`usb_section`, D193), so that the
//!   card also works in another Raspberry Pi.
//! * `armbian-env`: names merged into the `overlays=` line of
//!   `/boot/armbianEnv.txt`.
//! * `extlinux`: `.dtbo` paths merged into an `fdtoverlays` line of every
//!   entry (`label`) of `extlinux.conf`, placed after its `fdt`/`fdtdir`
//!   line.

pub use super::Install;

/// The methods with a writer. `none` means the board has no boot settings
/// TapKVM manages.
pub const METHODS: &[&str] = &["rpi-config-txt", "armbian-env", "extlinux"];

/// Choices the person installing makes (setup-pi.sh options).
#[derive(Debug, Clone)]
pub struct Options {
    /// Raspberry Pi 5: the CSI connector of the HDMI bridge (`cam0`, `cam1`).
    pub csi_port: String,
    /// Make the device-capable USB port a keyboard/mouse (D44). Off: the
    /// port's gadget overlay is left out and it stays a host port.
    pub usb_gadget: bool,
    /// The header's serial port is for a keyboard/mouse adapter: the profile's `serial.boot`
    /// (D195). Empty: the port stays as it is.
    pub serial: Vec<String>,
}

/// The file with the kernel's command line, from the folder of config.txt.
pub fn cmdline_file(config: &str) -> String {
    let get = |key: &str| last_value(&lines(config), key);
    get("os_prefix").unwrap_or_default() + &get("cmdline").unwrap_or_else(|| "cmdline.txt".into())
}

/// The value of `key=` that counts for every model: the last one outside a `[filter]`.
fn last_value(l: &[String], key: &str) -> Option<String> {
    let mut open = Vec::new();
    let mut v = None;
    for x in l {
        filters(&mut open, x);
        if let Some((k, val)) = x.trim().split_once('=')
            && k == key
            && open.is_empty()
        {
            v = Some(val.trim().to_string());
        }
    }
    v
}

/// The kernel's command line without a console on a serial port: the console would type into
/// the adapter. Only the first line with text is the command line. `None`: nothing to change.
pub fn without_serial_console(text: &str) -> Option<String> {
    let serial = |w: &str| {
        let port = w.strip_prefix("console=").or_else(|| w.strip_prefix("kgdboc="));
        port.is_some_and(|p| ["serial", "ttyAMA", "ttyS"].iter().any(|s| p.starts_with(s)))
    };
    let mut l = lines(text);
    let first = l.iter_mut().find(|x| !x.trim().is_empty())?;
    let keep: Vec<&str> = first.split_whitespace().filter(|w| !serial(w)).collect();
    let changed = keep.len() < first.split_whitespace().count();
    let new = (changed && !keep.is_empty()).then(|| keep.join(" "))?;
    *first = new;
    Some(join(&l))
}

/// The new file, what changed (empty = nothing to do) and notes that are
/// not changes (a choice the person made), in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub text: String,
    pub changes: Vec<String>,
    pub notes: Vec<String>,
}

/// Where each method's file usually is, in the order to look.
pub fn default_paths(method: &str) -> &'static [&'static str] {
    match method {
        "rpi-config-txt" => &["/boot/firmware/config.txt", "/boot/config.txt"],
        "armbian-env" => &["/boot/armbianEnv.txt"],
        "extlinux" => &["/boot/extlinux/extlinux.conf", "/boot/firmware/extlinux/extlinux.conf"],
        _ => &[],
    }
}

/// A value that lands in a boot file: no spaces, line breaks or quotes, so
/// it can neither split nor start a line.
fn safe(v: &str) -> bool {
    !v.is_empty() && v.chars().all(|c| c.is_ascii_alphanumeric() || "-_,=./+".contains(c))
}

/// `text` with the board's boot settings applied.
pub fn apply(b: &Install, o: &Options, text: &str) -> anyhow::Result<Outcome> {
    for ov in &b.overlays {
        anyhow::ensure!(safe(ov), "overlay {ov:?}: only letters, digits and - _ , = . / + are allowed");
    }
    match b.boot_config.as_str() {
        "rpi-config-txt" => config_txt(b, o, text),
        "armbian-env" => Ok(armbian_env(&b.overlays, text)),
        "extlinux" => extlinux(&b.overlays, text),
        "none" => anyhow::bail!("this board has no boot settings TapKVM manages (boot_config = none)"),
        m => anyhow::bail!("boot_config {m:?} has no writer (known: {})", METHODS.join(", ")),
    }
}

/// Lines of `text` (a missing final line break is added back on write).
fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::to_string).collect()
}

fn join(lines: &[String]) -> String {
    let mut s = lines.join("\n");
    s.push('\n');
    s
}

fn config_txt(b: &Install, o: &Options, text: &str) -> anyhow::Result<Outcome> {
    anyhow::ensure!(
        b.usb_section.chars().all(|c| c.is_ascii_alphanumeric()),
        "usb_section {:?}: a model filter such as pi4",
        b.usb_section
    );
    anyhow::ensure!(["cam0", "cam1"].contains(&o.csi_port.as_str()), "CSI port {:?}: cam0 or cam1", o.csi_port);
    let mut changes = Vec::new();
    let mut notes = Vec::new();
    // What to add, after the installer's choices: for every model, and for this one only.
    let mut want = Vec::new();
    let mut want_usb = Vec::new();
    // Lines of an earlier install that the choice of a host port makes wrong.
    let mut host_usb = Vec::new();
    for ov in &b.overlays {
        if ov.strip_prefix("tc358743,").is_some_and(|r| ["cam0", "cam1"].contains(&r)) {
            // Raspberry Pi 5: the connector the person chose (--pi5-port).
            want.push(format!("dtoverlay=tc358743,{}", o.csi_port));
        } else if ov.starts_with("dwc2") && !o.usb_gadget {
            notes.push("USB data port left as a normal host port (--no-usb-gadget)".to_string());
            host_usb.push(format!("dtoverlay={ov}"));
        } else if ov.starts_with("dwc2") && !b.usb_section.is_empty() {
            want_usb.push(format!("dtoverlay={ov}"));
        } else {
            want.push(format!("dtoverlay={ov}"));
        }
    }
    for s in &o.serial {
        anyhow::ensure!(safe(s), "serial boot setting {s:?}: only letters, digits and - _ , = . / + are allowed");
        want.push(s.clone());
    }
    let mut l = lines(text);
    // Is the line there for every model, or under this model's filter?
    let has = |l: &[String], line: &str, section: Option<&str>| {
        let mut open = Vec::new();
        l.iter().any(|x| {
            filters(&mut open, x);
            x.trim() == line && open.iter().map(String::as_str).eq(section)
        })
    };
    // Overlays add up. Of a setting, only the last value counts.
    let there = |w: &str| match w.split_once('=') {
        Some((k, v)) if !k.starts_with("dt") => last_value(&l, k).as_deref() == Some(v),
        _ => has(&l, w, None),
    };
    let missing: Vec<String> = want.into_iter().filter(|w| !there(w)).collect();
    let gpu = (b.gpu_mem > 0 && !l.iter().any(|x| x.trim_start().starts_with("gpu_mem="))).then(|| format!("gpu_mem={}", b.gpu_mem));
    let mut edited = false;
    // More contiguous memory for 1080p capture buffers.
    for x in l.iter_mut() {
        if x.trim() == "dtoverlay=vc4-kms-v3d" {
            *x = "dtoverlay=vc4-kms-v3d,cma-128".into();
            changes.push("dtoverlay=vc4-kms-v3d: cma-128".into());
            edited = true;
        }
    }
    if !missing.is_empty() || gpu.is_some() {
        // Appended lines belong to the last [section]: after a model filter
        // like [pi4] they would apply to that model only.
        let last = l.iter().rev().find(|x| x.trim_start().starts_with('[')).map(|x| x.trim().to_string());
        if last.as_deref().is_some_and(|s| s != "[all]") {
            l.push(String::new());
            l.push("[all]".into());
            changes.push(format!("opened an [all] section (the last one was {})", last.unwrap_or_default()));
        }
        for m in missing.into_iter().chain(gpu) {
            changes.push(format!("added {m}"));
            l.push(m);
        }
        edited = true;
    }
    // An update runs the installer too: a line that the owner added must not go away.
    for w in host_usb {
        if has(&l, &w, None) || has(&l, &w, Some(&b.usb_section)) {
            notes.push(format!("{w} is still in this file and takes the USB data port. Delete it, if you did not add it yourself"));
        }
    }
    // A card from another board: the line can also be the owner's own, so it stays.
    if !b.overlays.iter().any(|o| o.starts_with("dwc2")) {
        for x in l.iter().map(|x| x.trim()).filter(|x| x.starts_with("dtoverlay=dwc2") && x.contains("dr_mode=peripheral")) {
            if has(&l, x, None) {
                notes.push(format!(
                    "{x} is on for every model. Here it can turn off USB ports and Ethernet. Delete it, if you did not add it for this board"
                ));
            }
        }
    }
    for w in want_usb {
        // Older installs wrote it for every model: a card moved to a Pi 3 then lost its Ethernet.
        let mut every = true;
        let before = l.len();
        l.retain(|x| {
            let x = x.trim();
            if x.starts_with('[') {
                every = x == "[all]";
            }
            !(every && x == w)
        });
        let moved = l.len() < before;
        edited |= moved;
        if !has(&l, &w, Some(&b.usb_section)) {
            let mut open = Vec::new();
            l.iter().for_each(|x| filters(&mut open, x));
            if !open.is_empty() {
                l.push("[all]".into());
            }
            l.extend([format!("[{}]", b.usb_section), w.clone(), "[all]".into()]);
            changes.push(format!("{} {w} under [{}]", if moved { "moved" } else { "added" }, b.usb_section));
            edited = true;
        } else if moved {
            changes.push(format!("removed the second {w}"));
        }
    }
    Ok(Outcome { text: if edited { join(&l) } else { text.to_string() }, changes, notes })
}

/// Follow the `[filter]` lines of config.txt: `open` has the filters that a next line needs.
/// Filters of different kinds add up until `[all]`; a model filter replaces the last model.
fn filters(open: &mut Vec<String>, line: &str) {
    let Some(f) = line.trim().strip_prefix('[').and_then(|x| x.strip_suffix(']')) else { return };
    let model = |f: &str| f.starts_with("pi") || f.starts_with("cm");
    if f == "all" {
        return open.clear();
    }
    if model(f) {
        open.retain(|o| !model(o));
    }
    open.push(f.to_string());
}

fn armbian_env(overlays: &[String], text: &str) -> Outcome {
    if overlays.is_empty() {
        return Outcome { text: text.to_string(), changes: vec![], notes: vec![] };
    }
    let mut l = lines(text);
    let idx = l.iter().position(|x| x.starts_with("overlays="));
    let mut have: Vec<String> = idx.map(|i| l[i]["overlays=".len()..].split_whitespace().map(str::to_string).collect()).unwrap_or_default();
    let add: Vec<&String> = overlays.iter().filter(|o| !have.contains(o)).collect();
    if add.is_empty() {
        return Outcome { text: text.to_string(), changes: vec![], notes: vec![] };
    }
    let change = format!("overlays: added {}", add.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(" "));
    have.extend(add.into_iter().cloned());
    let line = format!("overlays={}", have.join(" "));
    match idx {
        Some(i) => l[i] = line,
        None => l.push(line),
    }
    Outcome { text: join(&l), changes: vec![change], notes: vec![] }
}

fn extlinux(overlays: &[String], text: &str) -> anyhow::Result<Outcome> {
    if overlays.is_empty() {
        return Ok(Outcome { text: text.to_string(), changes: vec![], notes: vec![] });
    }
    let mut l = lines(text);
    let word = |x: &str| x.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    let starts: Vec<usize> = (0..l.len()).filter(|&i| word(&l[i]) == "label").collect();
    anyhow::ensure!(!starts.is_empty(), "extlinux.conf has no entry (label) to add overlays to");
    let mut changes = Vec::new();
    // From the last entry back, so inserted lines don't move the ones still to do.
    for (k, &s) in starts.iter().enumerate().rev() {
        let end = starts.get(k + 1).copied().unwrap_or(l.len());
        let name = l[s].split_whitespace().nth(1).unwrap_or("?").to_string();
        let body = s + 1..end;
        let indent = body.clone().map(|i| &l[i]).find(|x| !x.trim().is_empty()).map(|x| x[..x.len() - x.trim_start().len()].to_string());
        let indent = indent.unwrap_or_else(|| "\t".into());
        if let Some(i) = body.clone().find(|&i| word(&l[i]) == "fdtoverlays") {
            let mut have: Vec<String> = l[i].split_whitespace().skip(1).map(str::to_string).collect();
            let add: Vec<String> = overlays.iter().filter(|o| !have.contains(o)).cloned().collect();
            if !add.is_empty() {
                changes.push(format!("{name}: fdtoverlays added {}", add.join(" ")));
                have.extend(add);
                let ind = l[i][..l[i].len() - l[i].trim_start().len()].to_string();
                l[i] = format!("{ind}fdtoverlays {}", have.join(" "));
            }
        } else {
            // After the device tree line, else after the kernel line, else at the entry's end.
            let after = body
                .clone()
                .rev()
                .find(|&i| ["fdt", "fdtdir", "devicetree"].contains(&word(&l[i]).as_str()))
                .or_else(|| body.clone().rev().find(|&i| ["linux", "kernel"].contains(&word(&l[i]).as_str())))
                .unwrap_or_else(|| body.clone().rev().find(|&i| !l[i].trim().is_empty()).unwrap_or(s));
            l.insert(after + 1, format!("{indent}fdtoverlays {}", overlays.join(" ")));
            changes.push(format!("{name}: fdtoverlays {}", overlays.join(" ")));
        }
    }
    changes.reverse();
    Ok(Outcome { text: if changes.is_empty() { text.to_string() } else { join(&l) }, changes, notes: vec![] })
}

#[cfg(test)]
#[path = "bootcfg_tests.rs"]
mod tests;
