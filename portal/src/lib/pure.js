// TapKVM admin page: helpers that touch neither the page nor the network.
//
// They live here so they can be tested without a browser: `cargo test`
// runs this file in a JavaScript engine written in Rust
// (crates/tapkvm-server/src/tests/js.rs). Rules for this file:
//   * no `document`, `window`, `fetch`, `location`, timers or the clock;
//   * plain functions of their arguments;
//   * loaded before app.js and preview.js (index.html), as a classic script,
//     so they can use its top-level names.
// Anything added here needs a case in tests/js.rs.

/** Did the server answer that the session ended? A 401 without a code. A wrong password
 *  or authenticator code in an open session is a 401 with one (`wrong_password`,
 *  `totp_invalid`…): its message is shown and the page stays. */
export const signedOut = (e) => e?.status === 401 && !e.code;

/** Bytes as a short decimal size: 999 B, 1 kB, 1.5 MB, 2.00 GB; "–" for unknown. */
export const fmtBytes = (n) => n == null ? "–" : n >= 1e9 ? (n / 1e9).toFixed(2) + " GB" : n >= 1e6 ? (n / 1e6).toFixed(1) + " MB" : n >= 1e3 ? (n / 1e3).toFixed(0) + " kB" : n + " B";

/** Bytes per second as a short rate: "1.5 MB/s". */
/** A disk's size the way its label says it (decimal units): 500.1 GB, 2.00 TB. */
export const fmtDisk = (n) => n == null ? "–" : n >= 1e12 ? (n / 1e12).toFixed(2) + " TB" : n >= 1e9 ? (n / 1e9).toFixed(1) + " GB" : fmtBytes(n);
/** A memory module's size from megabytes (binary units, as sold): 512 MB, 16 GB. */
export const fmtMemMb = (mb) => mb == null ? "–" : mb >= 1024 ? +(mb / 1024).toFixed(1) + " GB" : mb + " MB";
export const fmtRate = (n) => n == null ? "–" : fmtBytes(Math.round(n)) + "/s";

/** used / total as a percentage, 0 to 100 (0 when the total is unknown). */
export const pct = (used, total) => total > 0 ? Math.min(100, Math.max(0, used / total * 100)) : 0;

/** A round number at or above `v` for a graph's top: 1, 2 or 5 times a power of ten (at least `floor`). */
export const niceMax = (v, floor = 1) => {
  const x = Math.max(v || 0, floor), p = Math.pow(10, Math.floor(Math.log10(x)));
  return [1, 2, 5, 10].map((m) => m * p).find((m) => m >= x - 1e-9);
};

/** The points of a line graph as SVG "x,y x,y …": `vals` scaled into a
 *  `w` × `h` box where `max` is the top. The newest value sits at the right
 *  edge; with fewer than `slots` values the line starts part-way in, so a
 *  graph that has just started doesn't stretch two samples across the box.
 *  Missing values (null) are skipped. */
export const sparkPoints = (vals, w, h, max, slots) => {
  const n = Math.max(slots || vals.length, 2), top = max > 0 ? max : 1;
  return vals.map((v, i) => v == null ? null
    : `${(w * (n - vals.length + i) / (n - 1)).toFixed(1)},${(h - Math.min(Math.max(v, 0), top) / top * h).toFixed(1)}`)
    .filter(Boolean).join(" ");
};

/** Seconds as "2d 3h 4m" (zero parts left out, minutes always shown). */
export const fmtDur = (s) => { s = Math.floor(s); const d = Math.floor(s / 86400), h = Math.floor(s % 86400 / 3600), m = Math.floor(s % 3600 / 60); return (d ? d + "d " : "") + (h ? h + "h " : "") + m + "m"; };

/** A package name the Packages card will type into the terminal: nothing a
 *  shell could read as anything but one word (System → Terminal & packages, D67). */
export const PKG_RE = /^[a-z0-9][a-z0-9+._-]{0,99}$/;

/** Keyboard mapping for remote control (D44). The server and the USB keyboard
 *  it emulates speak physical key codes ("KeyA", "Digit1", US layout). */
export const tapkvmKeys = (() => {
  const NAMED = { " ": "Space", "-": "Minus", "=": "Equal", ",": "Comma", ".": "Period", "/": "Slash", ";": "Semicolon", "'": "Quote", "[": "BracketLeft", "]": "BracketRight", "\\": "Backslash", "`": "Backquote" };
  const SHIFTED = { "!": "Digit1", "@": "Digit2", "#": "Digit3", "$": "Digit4", "%": "Digit5", "^": "Digit6", "&": "Digit7", "*": "Digit8", "(": "Digit9", ")": "Digit0", "_": "Minus", "+": "Equal", "{": "BracketLeft", "}": "BracketRight", "|": "Backslash", ":": "Semicolon", '"': "Quote", "<": "Comma", ">": "Period", "?": "Slash", "~": "Backquote" };

  /** Physical key code of a keyboard event. On-screen and phone keyboards and
   *  some remote tools leave `code` empty, so derive it from `key` for the
   *  common keys. "" = unknown: nothing is sent. */
  function codeOf(e) {
    if (e.code) return e.code;
    const k = e.key || "";
    if (/^[a-z]$/i.test(k)) return `Key${k.toUpperCase()}`;
    if (/^[0-9]$/.test(k)) return `Digit${k}`;
    if (NAMED[k]) return NAMED[k];
    if (/^(Enter|Escape|Backspace|Tab|Delete|Insert|Home|End|PageUp|PageDown|Arrow(Up|Down|Left|Right)|F([1-9]|1[0-9]|2[0-4])|Media(PlayPause|TrackNext|TrackPrevious|Stop)|AudioVolume(Mute|Up|Down))$/.test(k)) return k;
    return "";
  }

  /** A character → the US-layout key that types it, and whether Shift is
   *  needed. null = can't be typed (the paste box skips it and says so). */
  function charKey(ch) {
    if (/^[a-z]$/.test(ch)) return { code: `Key${ch.toUpperCase()}`, shift: false };
    if (/^[A-Z]$/.test(ch)) return { code: `Key${ch}`, shift: true };
    if (/^[0-9]$/.test(ch)) return { code: `Digit${ch}`, shift: false };
    if (NAMED[ch]) return { code: NAMED[ch], shift: false };
    if (SHIFTED[ch]) return { code: SHIFTED[ch], shift: true };
    return null;
  }

  return { NAMED, SHIFTED, codeOf, charKey };
})();

/** Where the picture really is inside its element (D98). The canvas is drawn
 *  "object-fit: contain": scaled to fit, centred, with bars on two sides when
 *  the element's shape differs from the source's (full screen, phones, 16:10
 *  sources). `box` is the element's page rectangle, `w`×`h` the picture size.
 *  Returns the picture's own page rectangle. */
export function pictureBox(box, w, h, mode = "fit") {
  if (mode === "stretch" || !w || !h || !box.width || !box.height) return { left: box.left, top: box.top, width: box.width, height: box.height };
  // fit: as large as fits (bars); fill: covers the element (edges cut off).
  const scale = mode === "fill" ? Math.max(box.width / w, box.height / h) : Math.min(box.width / w, box.height / h);
  const width = w * scale, height = h * scale;
  return { left: box.left + (box.width - width) / 2, top: box.top + (box.height - height) / 2, width, height };
}

/** D134: where to schedule the next decoded audio chunk in the browser
 *  preview. A jitter buffer that starts at 60 ms; when a chunk arrives too
 *  late to follow the previous one (the queue ran dry, e.g. behind a video
 *  keyframe on Wi-Fi) it grows by 40 ms, up to 300 ms, and the chunk starts
 *  after a fresh buffer with a short fade-in (`fade: true`); 10 s without a
 *  dropout shrinks it by 10 ms, down to 40 ms. Far too much queued (the tab
 *  was in the background) starts over too. All times in seconds.
 *  st = {next, target, calmSince}; returns {at, fade, st}. */
export const AUDIO_JITTER = { start: 0.06, min: 0.04, max: 0.3, step: 0.04, calm: 10, decay: 0.01 };
export function audioSchedule(st, now, duration) {
  const J = AUDIO_JITTER;
  let { next, target, calmSince } = st || {};
  if (!(target > 0)) target = J.start;
  if (!(calmSince >= 0)) calmSince = now;
  let fade = false;
  if (!(next > 0)) {
    next = now + target;
    fade = true;
  } else if (next < now + 0.005) {
    target = Math.min(J.max, target + J.step);
    calmSince = now;
    next = now + target;
    fade = true;
  } else if (next > now + target + J.max) {
    next = now + target;
    fade = true;
  } else if (now - calmSince >= J.calm) {
    target = Math.max(J.min, target - J.decay);
    calmSince = now;
  }
  const at = next;
  return { at, fade, st: { next: next + duration, target, calmSince } };
}

/** The preview's audio checkbox (D134): while the box sends no sound (HDMI
 *  sound streaming switched off, or no sound connected) it shows unchecked
 *  and can't be used; the viewer's own choice (`want`) comes back with the sound. */
export function audioBox(serverAudio, want) {
  const off = serverAudio === "disabled" || serverAudio === "unavailable";
  const title = serverAudio === "disabled" ? "HDMI sound streaming is off on this device (Settings → Video & audio → Audio)"
    : serverAudio === "unavailable" ? "This box has no HDMI sound right now (not connected)" : "";
  return { checked: off ? false : !!want, disabled: off, title };
}

/** Live preview: why to end it after `quietMs` with nothing from the box
 *  ("" while it is fine). `heard`: the box answered at least once. The box
 *  pings every 5 s, so 20 s of quiet means the link is gone. */
export function previewSilent(quietMs, heard) {
  if (quietMs < 20000) return "";
  return heard
    ? "Nothing from the box for 20 s: the connection was lost. Click Start to connect again."
    : "Could not connect to the box within 20 s. Click Start to try again.";
}

/** Does a key event go to the source? Only while this page controls it, the
 *  preview is the page shown, no dialog asks something over it, and the key
 *  isn't typed into a field (`tag`). */
export function shouldForwardKey(kvm, pageHidden, tag, dialogOpen) {
  return Boolean(kvm && kvm.you && !pageHidden && !dialogOpen && !/^(INPUT|TEXTAREA|SELECT)$/.test(tag || ""));
}

/** How the picture fills its element: "stretch" (the default, D133: the
 *  whole element, the shape changes), "fit" (bars) or "fill" (cropped). */
// Keys the page takes from the browser in full screen while you control the
// source: every key except Esc, so Esc always leaves full screen (D142).
export const LOCKED_KEYS = [
  ..."ABCDEFGHIJKLMNOPQRSTUVWXYZ".split("").map((c) => `Key${c}`),
  ..."0123456789".split("").map((d) => `Digit${d}`), ..."0123456789".split("").map((d) => `Numpad${d}`),
  ...Array.from({ length: 12 }, (_, i) => `F${i + 1}`),
  "Tab", "Backquote", "Minus", "Equal", "BracketLeft", "BracketRight", "Backslash", "Semicolon", "Quote",
  "Comma", "Period", "Slash", "Space", "Enter", "Backspace", "Delete", "Insert", "Home", "End", "PageUp",
  "PageDown", "ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight", "MetaLeft", "MetaRight", "AltLeft",
  "AltRight", "ControlLeft", "ControlRight", "ShiftLeft", "ShiftRight", "CapsLock", "ContextMenu",
  "PrintScreen", "Pause", "ScrollLock", "NumLock", "NumpadAdd", "NumpadSubtract", "NumpadMultiply",
  "NumpadDivide", "NumpadDecimal", "NumpadEnter", "IntlBackslash",
];

/** The keyboard lock in full screen (D142): every key but Esc goes to the
 *  source while this page is in full screen *and* controls it, however that
 *  came about (control taken from the full-screen bar included). `keyboard`
 *  is navigator.keyboard, or nothing where the browser has no Keyboard Lock.
 *  Call update() whenever full screen or control changes. */
export function fullScreenKeys(keyboard) {
  let locked = false;
  return {
    update(inFullScreen, inControl) {
      const want = Boolean(inFullScreen && inControl);
      if (want && !locked && keyboard && keyboard.lock) {
        locked = true;
        // Refused (not really full screen yet, a policy): try again at the next change.
        Promise.resolve(keyboard.lock(LOCKED_KEYS)).catch(() => { locked = false; });
      } else if (!want && locked) {
        locked = false;
        if (keyboard && keyboard.unlock) keyboard.unlock();
      }
    },
    get locked() { return locked; },
  };
}

/** Control and full screen (D133, D142): leaving full screen gives back
 *  control taken while in full screen; control taken in the page stays.
 *  `release` sends the release. Call update() whenever either changes. */
export function fullScreenControl(release) {
  let fs = false, you = false, takenInFullScreen = false;
  return {
    update(inFullScreen, inControl) {
      inFullScreen = Boolean(inFullScreen); inControl = Boolean(inControl);
      if (inControl && !you) takenInFullScreen = inFullScreen;
      if (!inControl) takenInFullScreen = false;
      const leaving = fs && !inFullScreen;
      fs = inFullScreen; you = inControl;
      if (leaving && you && takenInFullScreen) { takenInFullScreen = false; release(); }
      if (leaving) takenInFullScreen = false;
    },
  };
}

/** Removing a device and deleting a group ask first, with what they change
 *  (D142), like every other delete. `ask` is the page's confirmDialog,
 *  `request` its api(); nothing is sent unless the answer is yes. */
export async function removeDevice(device, { ask, request }) {
  const owner = device.username ? ` (${device.username})` : "";
  // Plain text: the page's confirm dialog shows it with textContent.
  const msg = `Remove the device "${device.name}"${owner}? It is disconnected now and has to sign in again to connect.`;
  const ok = await ask(msg, { title: "Remove device", action: "Remove", danger: true });
  if (!ok) return false;
  await request(`/api/devices/${device.id}`, { method: "DELETE" });
  return true;
}
export async function deleteGroup(group, { ask, request }) {
  const msg = `Delete the group "${group.name}"? Its members lose the permissions it gives them. ` +
    `You cannot delete a group that still has members. Move them to another group first.`;
  const ok = await ask(msg, { title: "Delete group", action: "Delete group", danger: true });
  if (!ok) return false;
  await request(`/api/groups/${group.id}`, { method: "DELETE" });
  return true;
}

/**
 * D142 accepted risks. The server answers an action that can do harm with
 * 409 {code: "risk_required", risk, reason}; the page shows the reason in its
 * own dialog with an "I understand the risk" box, and on Confirm sends the
 * same request once more with `risk_ack`. Another risk can come up then: it is
 * asked too, and `risk_ack` has all accepted codes. `send(extra)` makes the request
 * with `extra` added; Cancel throws "cancelled" (the page's guard stays quiet).
 */
export async function riskRetry(send, { ask }) {
  const accepted = [];
  for (;;) {
    try {
      return await send(accepted.length ? { risk_ack: accepted.join(",") } : {});
    } catch (e) {
      // The same question again: the answer does not help.
      if (!e || e.code !== "risk_required" || !e.risk || accepted.includes(e.risk)) throw e;
      const ok = await ask(e.reason || e.message,
        { title: "Accept the risk?", action: "Go ahead", danger: true, check: true, checkLabel: "I understand the risk" });
      if (!ok) { const c = new Error("cancelled"); c.cancelled = true; throw c; }
      accepted.push(e.risk);
    }
  }
}
/** A JSON POST through [riskRetry]: the resent body keeps every field. */
export function withRisk(path, body, deps) {
  return riskRetry((extra) => deps.request(path, { method: "POST", body: { ...body, ...extra } }), deps);
}

/** A storage location's path plus a sub-folder: no doubled or trailing slash. */
export function joinDirPath(locPath, sub) {
  const s = String(sub || "").split("/").map((x) => x.trim()).filter(Boolean).join("/");
  return locPath + (s ? "/" + s : "");
}
/** A saved folder → `{loc, sub}` (the longest location it is inside), or null. */
export function splitDirPath(locations, dir) {
  if (!dir) return null;
  const loc = (locations || []).filter((l) => dir === l.path || dir.startsWith(l.path + "/")).sort((a, b) => b.path.length - a.path.length)[0];
  return loc ? { loc: loc.path, sub: dir.slice(loc.path.length).replace(/^\/+/, "") } : null;
}
/** The "Folder: …" line under a location picker, or why the sub-folder isn't allowed. */
export function recFolderLine(locations, locPath, sub) {
  const s = String(sub || "").trim();
  if (s.startsWith("/") || s.split("/").some((p) => p.trim() === "..")) return "Folder: a sub-folder starting with / or containing .. is not allowed";
  return `Folder: ${joinDirPath(locPath, s)}`;
}
/** The note beside a location on the system disk that wears. */
export function wearNote(place) {
  return place && place.wears ? "On the system disk: recording wears it out, and starting asks you to confirm." : "";
}

/** Item 9: how the Files viewer shows a file (by its name; the server sends
 *  web pages and SVG only as text, so those are download-only here), and
 *  whether it is too big to show at once. Text and video come in parts. */
export const VIEW_KINDS = {
  text: ["txt", "log", "md", "json", "conf", "cfg", "ini", "toml", "yaml", "yml", "csv", "sh", "service"],
  image: ["png", "jpg", "jpeg", "gif", "webp"],
  pdf: ["pdf"],
  video: ["mkv", "webm", "mp4"],
};
export const VIEW_LIMITS = { image: 20 * 1024 * 1024, pdf: 50 * 1024 * 1024 };
export const TEXT_CHUNK = 1024 * 1024;
export function viewerKind(name, size) {
  const dot = String(name).lastIndexOf(".");
  const ext = dot > 0 ? String(name).slice(dot + 1).toLowerCase() : "";
  const kind = Object.keys(VIEW_KINDS).find((k) => VIEW_KINDS[k].includes(ext)) || "none";
  return { kind, tooBig: VIEW_LIMITS[kind] != null && size > VIEW_LIMITS[kind] };
}
/** The next part of a text file to load: bytes start..end (inclusive), and
 *  whether more follows; null when nothing is left. */
export function nextTextRange(offset, total) {
  if (offset >= total) return null;
  const end = Math.min(offset + TEXT_CHUNK, total) - 1;
  return { start: offset, end, more: end + 1 < total };
}

/** GA3: what the page's one 2-second timer fetches. Nothing while the tab
 *  is hidden; the status everywhere (permissions, elevation, the log badge);
 *  on the dashboard (dashboard.view) the statistics every POLL_GAPS.stats ms,
 *  the viewers list with users.view, and the connected devices every
 *  POLL_GAPS.connected ms. `statsAge`/`connectedAge`: ms since each was asked. */
export const POLL_GAPS = { stats: 5000, connected: 30000 };

/** P-A9: the dashboard's words for where the database is saved: the
 *  detected disk kind ("SD card", "SSD"…), or the system disk when unknown. */
export function diskWords(kind) {
  return { button: `Save to ${kind || "disk"} now`, db: `in RAM, verified saves to the ${kind || "system disk"}` };
}

/** P-A8: the dashboard's recording button. A click from the state it shows
 *  (`active`) calls `route`, with `busy` as its label meanwhile; the answer's
 *  `active` then gives the label (recLabel). */
export function recToggleNext(active) {
  return active ? { route: "/api/recording/stop", busy: "Stopping…" } : { route: "/api/recording/start", busy: "Starting…" };
}
export function recLabel(active) { return { text: active ? "Stop recording" : "Start recording", danger: !!active }; }

/** P-A5: is the answer to request number `seq` newer than the one shown
 *  (`lastSeq`)? Older answers that arrive late are dropped. */
export function acceptReply(lastSeq, seq) { return seq > lastSeq; }

// ---- Table rows of the dashboard and Clients pages (GA2). Each takes the
// API's list and returns the table's HTML (heading row first); every text
// goes through esc() and every id through Number(). `time` formats a Unix
// time (the page passes fmtTime). tests/js.rs renders each twice with
// markup in every field.
export const USB_SPEED = { "1.5": "USB 1 low", "12": "USB 1.1", "480": "USB 2", "5000": "USB 3", "10000": "USB 3.1", "20000": "USB 3.2" };

/** The roles Clients → Users → Add user offers (P-A3): "admin" only to
 *  someone who holds every permission in the catalogue (`cat.perms`), since
 *  the server refuses to make an administrator for anyone else. */
export function addUserRoles(perms, cat) {
  const roles = [{ value: "viewer", label: "viewer (apps only)" }];
  const all = (cat?.perms || []).map((p) => p.key);
  if (all.length && all.every((k) => (perms || []).includes(k))) roles.push({ value: "admin", label: "admin (web GUI, needs elevation)" });
  return roles;
}

/** Settings → Security → Sessions: is "Sign out" offered on row `x`? Your
 *  own sign-ins (not this browser); someone else's with devices.manage or
 *  users.manage (the server asks for the code for a user manager's). `me` is
 *  your user id. */
export function canSignOut(x, me, perms) {
  return !x.current && (x.user_id === me || permAllows(perms, "devices.manage|users.manage"));
}

/** Lynis tests that a Fix under Security checks answers: the title of the check. */
export const LYNIS_CHECKS = {
  "SSH-7408": "SSH server hardened",
  "KRNL-6000": "Kernel network and memory protections",
  "NETW-3200": "Unused network protocols blocked",
  "STRG-1846": "Unused network protocols blocked",
  "BANN-7126": "Login banner",
  "BANN-7130": "Login banner",
  "AUTH-9328": "New files private by default",
  "ACCT-9628": "Security audit log (auditd)",
  "DEB-0280": "Private temporary folder per login",
  "DEB-0810": "Critical bugs shown before upgrading",
  "DEB-0831": "Services restarted after updates",
};
// The SSH options that Fix sets. Lynis also asks for others, such as another port.
export const LYNIS_SSH = /^(AllowAgentForwarding|AllowTcpForwarding|ClientAliveCountMax|LogLevel|MaxAuthTries|TCPKeepAlive|X11Forwarding)\b/i;
export function lynisCheck(f) {
  return f.id === "SSH-7408" && !LYNIS_SSH.test(f.details || "") ? "" : LYNIS_CHECKS[f.id] || "";
}

/** Settings → Device → Storage: does saving move the system log? That goes
 *  through the root helper and needs system.manage and the code. `old` and
 *  `wasAuto` are what is saved, `next` and `auto` the form. */
export function storageMovesJournal(old, wasAuto, next, auto) {
  return auto !== wasAuto || ["journal_on_sd", "journal_sync_minutes", "journal_max_mb"].some((k) => next[k] !== old[k]);
}

/** Settings → Network → Firewall: `rule` added to `rules`. Only a rule for
 *  the same port, protocol and source is replaced (`replaced`: the page asks
 *  first); the same port from another source stays beside it. No source = anyone. */
export function fwMerge(rules, rule) {
  const same = (x) => x.port === rule.port && x.proto === rule.proto && (x.from || "") === (rule.from || "");
  return { rules: (rules || []).filter((x) => !same(x)).concat([rule]), replaced: (rules || []).some(same) };
}

/** Security checks → Lynis → Accept risk: the reason on one line (line
 *  breaks and tabs become spaces) and its length in characters, as the
 *  server counts them (api/compliance.rs LYNIS_NOTE_LEN). */
export const LYNIS_NOTE = { min: 5, max: 300 };
export function lynisNote(raw) {
  const note = String(raw ?? "").replace(/[\r\n\t]/g, " ").trim();
  const n = [...note].length;
  const error = n < LYNIS_NOTE.min || n > LYNIS_NOTE.max ? `Say why in ${LYNIS_NOTE.min} to ${LYNIS_NOTE.max} characters (now ${n}).` : "";
  return { note, error };
}

/** Settings → Network → Setup hotspot: the password typed twice. Its
 *  length counts bytes, as the root helper does (WPA: 8 to 63). An empty
 *  password keeps the saved one. */
export const HOTSPOT_PASS = { min: 8, max: 63 };
export function samePassword(a, b) { return String(a ?? "") === String(b ?? ""); }
export function hotspotPassError(pass, again) {
  if (!samePassword(pass, again)) return "The two passwords do not match.";
  if (!pass) return "";
  const bytes = [...pass].reduce((n, c) => { const u = c.codePointAt(0); return n + (u < 0x80 ? 1 : u < 0x800 ? 2 : u < 0x10000 ? 3 : 4); }, 0);
  return bytes < HOTSPOT_PASS.min || bytes > HOTSPOT_PASS.max ? `The password needs ${HOTSPOT_PASS.min} to ${HOTSPOT_PASS.max} characters (an accented letter counts as two).` : "";
}

/** Files → Upload: where each picked file goes in folder `dir`, and
 *  whether that name is already taken there (a file, or a folder: `dir`),
 *  from the listing the page shows (`entries`), so the page asks first. */
export function uploadPlan(entries, files, dir) {
  const have = new Map((entries || []).map((e) => [e.name, e]));
  return [...(files || [])].map((f) => {
    const e = have.get(f.name);
    return { name: f.name, dest: (dir === "/" ? "" : dir) + "/" + f.name, exists: !!e, dir: !!e && e.kind === "dir" };
  });
}

/** The limits the page checks, the same as the server's (tests: GC9):
 *  [lowest, highest] each. The number fields in index.html carry them too. */
export const F2B = { maxretry: [2, 20], findtime_min: [1, 1440], bantime_min: [1, 10080] };
export const FORM_LIMITS = {
  fail2ban: { ...F2B, ignoreip: 20 },
  password_min_length: [8, 64],
  hotspot_pass: [HOTSPOT_PASS.min, HOTSPOT_PASS.max],
  lynis_note: [LYNIS_NOTE.min, LYNIS_NOTE.max],
  budget_kbps: [1000, 200000],
  max_viewers: [1, 100],
  /** Number fields by the setting they write (their data-setting), [lowest, highest]
   *  (item 16 GF3). Fields whose limits the API sends (data-limits="api") are not here. */
  schema: {
    "auth.password_min_length": [8, 64],
    "sysupdates.day": [1, 31],
    "backup.keep": [1, 100],
    "fail2ban.maxretry": F2B.maxretry,
    "fail2ban.findtime_min": F2B.findtime_min,
    "fail2ban.bantime_min": F2B.bantime_min,
    "firewall.port": [1, 65535],
    "ha.mqtt_port": [1, 65535],
    "ha.rtsp_port": [1024, 65535],
    "kvm.jiggle_secs": [0, 3600],
    "kvm.rel_scale": [0.1, 10],
    "kvm.type_delay_ms": [0, 200],
    "kvm.usb_ma": [2, 900],
    "power.button_line": [0, 511],
    "power.led_line": [0, 511],
    "power.long_ms": [3000, 15000],
    "power.press_ms": [100, 2000],
    "power.reset_line": [0, 511],
    "quality.budget_kbps": [1000, 200000],
    "recording.max_minutes": [0, 1440],
    "server.max_viewers": [1, 100],
    "stream.plain_port": [1024, 65535],
  },
};

/** Security checks → fail2ban → Limits: what is wrong with `v` ({maxretry,
 *  findtime_min, bantime_min, ignoreip: []}), "" when it may be sent. */
export function f2bError(v) {
  const L = FORM_LIMITS.fail2ban;
  const out = (n, [lo, hi]) => !(Number.isInteger(n) && n >= lo && n <= hi);
  if (out(v.maxretry, L.maxretry)) return `Failed logins before a ban: ${L.maxretry[0]} to ${L.maxretry[1]}.`;
  if (out(v.findtime_min, L.findtime_min)) return `Counted over: ${L.findtime_min[0]} to ${L.findtime_min[1]} minutes.`;
  if (out(v.bantime_min, L.bantime_min)) return `Ban length: ${L.bantime_min[0]} to ${L.bantime_min[1]} minutes.`;
  if ((v.ignoreip || []).length > L.ignoreip) return `At most ${L.ignoreip} never-banned addresses.`;
  return "";
}

/** Logs → live: what to say for the EventSource's readyState (0 connecting,
 *  1 open, 2 closed for good). */
export function liveLogNote(readyState) {
  if (readyState === 1) return "";
  if (readyState === 0) return "Live updates paused: reconnecting to the box…";
  return "Live updates stopped: the connection to the box ended (signed out, or the box restarted). Tick live again to restart them.";
}
/** Has the box stopped answering? Only after a status request without an answer
 *  (`failed`), and more than 10 s after the last answer of any kind. */
export function boxSilent(failed, lastAnswer, now) { return !!failed && now - (lastAnswer || 0) > 10000; }
/** Is the server's version (`now`) another one than the page first saw? */
export function versionChanged(first, now) { return !!first && !!now && first !== now; }
/** Top bar: with `left` seconds of elevation, the badge text and which of
 *  Lock / Elevate is shown (exactly one of them). */
export function elevationView(left) {
  const s = Math.max(0, Math.round(left));
  return s ? { badge: `elevated ${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`, lock: true, elevate: false } : { badge: "", lock: false, elevate: true };
}

// Rows of the System page's tables (GB6), built here so they can be tested
// without a browser: the same data gives the same row (render twice), and
// every value goes through esc(). `time` is the page's fmtTime, `now` the
// clock in seconds (pure.js reads neither).
export const gbOf = (b) => b == null ? "" : `${(b / 1e9).toFixed(1)} GB`;

/** An error of a follow-up poll that can pass by itself: no answer, or a server that starts or is busy. */
export function passes(e) { return !e.status || e.status >= 500; }
/** Milliseconds until the Jobs table is looked at again, or null. The system updates can take hours. */
export function jobsPoll(jobs, waiting) {
  const running = jobs.filter((j) => j.running);
  if (!running.length && !waiting) return null;
  return running.some((j) => j.id !== "system_updates") ? 2500 : 10000;
}

// System → Jobs → All other system updates (D197). `d` is the answer of
// GET /api/jobs/system_updates, `time` the page's fmtTime.
/** The day ("first-sunday" or "15") as the form's three fields, and back. */
export function suDay(day) {
  const [nth, weekday] = String(day).split("-");
  return weekday ? { nth, weekday, date: 1 } : { nth: "date", weekday: "sunday", date: +nth };
}
export function suDayKey({ nth, weekday, date }) { return nth === "date" ? String(date) : `${nth}-${weekday}`; }
export const SU_STEPS = {
  start: "starting", lock: "waiting for the package manager", repair: "repairing an interrupted installation", lists: "reading the package lists",
  install: "installing the updates", autoremove: "removing packages that nothing needs", clean: "deleting downloaded packages", finish: "finishing",
};
export const SU_RESTART = { ask: "asks a person", needed: "by itself in the window", never: "never" };
/** The state beside the title: words and colour. */
export function suChip(d) {
  const h = d.helper || {};
  if (h.unsupported) return ["not available", ""];
  if (h.error) return ["unknown", "warn"];
  if (h.running) return h.still_running ? ["takes long", "warn"] : ["running…", ""];
  if (d.restart?.pending) return ["restart needed", "warn"];
  if (["failed", "interrupted"].includes(h.run?.status)) return [`last run ${h.run.status}`, "err"];
  return d.job.schedule === "off" ? ["off", ""] : [d.job.schedule, "ok"];
}
export function suRows(d, time) {
  const h = d.helper || {}, r = h.run, off = d.job.schedule === "off", checked = d.restart?.checked;
  return [
    ["Not available", h.unsupported],
    ["Fault", h.error],
    ["Schedule", off ? "off" : d.when],
    ["Next", off || !d.next ? null : time(d.next)],
    ["Restart", SU_RESTART[d.restart?.mode]],
    ["Now", h.running ? h.still_running || SU_STEPS[r?.step] || "running" : null],
    ["Last run", suLastRun(d, time)],
    ["Notes", h.running ? null : (r?.notes || []).join(" ")],
    ["Did not start", d.refused ? `${time(d.refused.at)}: ${d.refused.text}` : null],
    ["After the restart", checked ? `${time(checked.at)}: ${checked.text}` : null],
  ];
}
/** Without an answer of the helper: what the server recorded, or nothing. */
export function suLastRun({ helper: h = {}, job }, time) {
  if (h.running) return null;
  if (h.error) return job.last ? `${time(job.last)}: ${job.result || ""}` : null;
  return h.run ? `${time(h.run.id)}: ${h.run.status}. ${h.run.message || ""}` : "never";
}
/** Does something move, so that the card looks again: a run, the countdown, the restart, a helper that does not answer? */
export function suMoves(d) {
  const h = d.helper || {}, r = d.restart || {};
  return !!(h.running || h.error || r.countdown != null || r.pending?.requested);
}
/** The run that the log belongs to. It changes when a run starts and when it ends. */
export function suRunKey(d) { const h = d?.helper || {}; return h.run ? `${h.run.id} ${!!h.running}` : null; }
/** Why the list of packages is empty. */
export function suNoChanges(d) {
  const h = d.helper || {};
  if (h.error) return "Not known: the system helper did not answer.";
  if (!h.run) return "No run yet.";
  return h.running ? "This run changed no packages so far." : "The last run changed no packages.";
}
/** `299` → "4:59". */
export function countdown(s) { return `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}`; }
/** The restart that the updates wait for: what to say and which buttons, or null. */
export function suWaiting(d, time) {
  const r = d.restart || {}, p = r.pending;
  if (!p) return null;
  const how = p.requested ? "The device restarts now."
    : r.countdown != null ? `The device restarts in ${countdown(r.countdown)}.`
    : p.after ? `Postponed to ${time(p.after)}.`
    : p.automatic ? `In the window, the device restarts by itself.${p.blocked ? ` Not so far: ${p.blocked}.` : ""}` : "";
  return { text: `The updates need a restart of the device: ${p.reason}. ${how}`.trim(), now: !p.requested, later: !p.requested && !p.after && r.mode !== "never" };
}
/** The banner of the restart that comes (`restart_notice` of GET /api/status), or null. */
export function restartNote(n) {
  if (n?.seconds == null) return null;
  return { text: `The device restarts after system updates: ${n.reason}.`, left: countdown(n.seconds), hour: !!n.can_postpone };
}
/** The sizes that the encoder in use can do, in one sentence, and why. */
export function encoderLimitText(v) {
  const names = [["p2160", "4K"], ["p1440", "1440p"], ["p1200", "1200p"], ["p1080", "1080p"], ["p720", "720p"]];
  const list = (r) => names.filter(([k]) => r?.[k] > 0).map(([k, n]) => `${n} at ${Number(r[k])}`).join(", ");
  const l = v.limit;
  if (!l) return "";
  const more = list(l.on_request) !== list(l.auto) ? ` If you select it: ${list(l.on_request)}.` : "";
  return `The encoder in use can do these sizes (frames a second): ${list(l.auto)}.${more} Reason: ${l.reason}.`;
}
export const BACKUP_KIND = { manual: "by hand", scheduled: "scheduled", uploaded: "uploaded" };

/** Does `perms` allow `spec` ("a" or "a|b": any of them)? */
export function permAllows(perms, spec) {
  return String(spec || "").split("|").some((p) => p && (perms || []).includes(p));
}

// Which permission (D49) each tab needs; any one of the list is enough. An
// empty list: every admin-page account (Settings holds your own authenticator
// and sessions). The first allowed one opens when the asked one is not allowed.
export const TAB_PERMS = {
  dashboard: ["dashboard.view"],
  preview: ["preview.view"],
  clients: ["users.view"],
  system: ["system.manage", "ssh.manage", "logs.view"],
  files: ["files.read"],
  logs: ["logs.view", "audit.view"],
  compliance: ["compliance.view"],
  settings: [],
};
export function tabShown(tab, perms) {
  const need = Object.hasOwn(TAB_PERMS, tab) ? TAB_PERMS[tab] : null;
  return !!need && (!need.length || permAllows(perms, need.join("|")));
}

/**
 * Is a control shown? Only when the page's state shows it (`stateShown`) and
 * the user holds its permission (`perm`, "a|b"; none: no permission needed).
 * markPerms uses it, so it never shows a control the state hides (D175).
 */
export function visible(perm, stateShown, perms) {
  return !!stateShown && (!perm || permAllows(perms, perm));
}

/**
 * Answers that can arrive out of order (P-A5, P-C15): `next()` numbers a
 * request, `isLatest(n)` says whether its answer is still the newest one
 * asked for (older answers are dropped).
 */
export function latestOnly() {
  let seq = 0;
  return { next: () => ++seq, isLatest: (n) => n === seq };
}

// Integrations status (item 13): look again every POLL_EVERY_MS while a
// camera is starting, MQTT is connecting or audit forwarding has not got its
// first entry out, for at most POLL_FOR_MS after the page (re)loaded it.
export const POLL_EVERY_MS = 2000;
export const POLL_FOR_MS = 30000;
export function haPollNeeded(r, elapsedMs) {
  if (!r || elapsedMs >= POLL_FOR_MS) return false;
  return !!((r.rtsp_enabled && !r.rtsp_status?.listening) || (r.mqtt_enabled && !r.mqtt_status?.connected));
}
export function afPollNeeded(r, elapsedMs) {
  if (!r || !r.target || elapsedMs >= POLL_FOR_MS) return false;
  const s = r.status || {};
  return s.queued > 0 || (!s.sent && !s.last_error);
}

// Each entry once: case and a trailing "/" don't make a new one; the first spelling stays.
export function uniqueList(items) {
  const seen = new Set();
  return (items || []).filter((x) => {
    const k = String(x).trim().toLowerCase().replace(/\/+$/, "");
    if (!k || seen.has(k)) return false;
    seen.add(k);
    return true;
  });
}

// The NTP servers line on Settings → Device → Clock: the helper's ordered list when it
// sends one, else the parts it sent, each server once.
export function ntpServerLine(ntp) {
  if (!ntp) return "public pool";
  if (ntp.error) return ntp.error;
  const list = ntp.servers || uniqueList([...(ntp.extra || []), ...(ntp.dhcp || []), ntp.gateway].filter(Boolean));
  return list.join(", ") || "public pool";
}

/**
 * A dialog form's values as a browser would submit them (item 16 F1):
 * `fields` = [{name, type, value, checked, selected, disabled, noValue}].
 * A radio group gives the checked one's value (none checked: no key); a
 * checkbox gives true/false, or the ticked values when several share a
 * name; select-multiple gives the selected values; everything else its
 * text as typed (passwords are never trimmed). Unnamed, disabled and
 * `data-no-value` fields (hidden username partners) are left out.
 */
export function formValues(fields) {
  const out = {};
  const boxes = {};
  for (const f of fields || []) if (f.name && f.type === "checkbox" && !f.disabled && !f.noValue) boxes[f.name] = (boxes[f.name] || 0) + 1;
  for (const f of fields || []) {
    if (!f.name || f.disabled || f.noValue) continue;
    if (f.type === "radio") { if (f.checked) out[f.name] = f.value; continue; }
    if (f.type === "checkbox") {
      if (boxes[f.name] > 1) { out[f.name] = out[f.name] || []; if (f.checked) out[f.name].push(f.value); } else out[f.name] = !!f.checked;
      continue;
    }
    if (f.type === "select-multiple") { out[f.name] = [...(f.selected || [])]; continue; }
    out[f.name] = f.value;
  }
  return out;
}

/** Bytes of `s` in UTF-8 (an accented letter counts 2, most emoji 4). */
export function utf8Len(s) {
  let n = 0;
  for (const ch of String(s || "")) {
    const c = ch.codePointAt(0);
    n += c < 0x80 ? 1 : c < 0x800 ? 2 : c < 0x10000 ? 3 : 4;
  }
  return n;
}

/** The user name an "Add client" name becomes, or "" when too short (item 16 F7; api/users.rs client_username). */
export function clientUsername(name) {
  const u = [...String(name || "").trim()].map((c) => (/[A-Za-z0-9._-]/.test(c) ? c : "-")).slice(0, 32).join("");
  return u.length < 2 ? "" : u;
}

/** Why a firewall note is refused, or "" (item 16 F9; the server's firewall::note_problem). */
export function fwNoteProblem(note) {
  const s = String(note || "");
  const bad = [...new Set([...s].filter((c) => !/[A-Za-z0-9 ._:\/-]/.test(c)))];
  if (bad.length) return `Letters, digits, space and . _ - : / only (not ${bad.map((c) => (c < " " ? "a control character" : c)).join(" ")})`;
  return [...s].length > 48 ? "At most 48 characters" : "";
}

/** Why a Wi-Fi network name is refused, or "" (item 16 F8: 1–32 bytes, as the root helper counts). */
export function ssidProblem(s) {
  const n = utf8Len(s);
  if (n === 0) return "Required";
  return n > 32 ? `At most 32 bytes (this is ${n}, accented letters and emoji count 2–4)` : "";
}

/** Why a WPA password is refused, or "": 8–63 bytes; empty is an open network where `optional`. */
export function wifiPskProblem(p, optional) {
  const n = utf8Len(p);
  if (n === 0) return optional ? "" : "Required";
  if (n < 8) return "At least 8 characters";
  return n > 63 ? `At most 63 bytes (this is ${n}, accented letters and emoji count 2–4)` : "";
}

/**
 * The web-account password rule from the server (`/api/session`
 * password_rules, item 16 F3): label text and the dialog's limits.
 */
export function passwordRules(rules) {
  const min = Number(rules?.min) || 8;
  const max = Number(rules?.max) || 128;
  return { label: `at least ${min} characters, not your user name, not a common password`, minlength: min, maxlength: max };
}

/** The index of the first field a person can type in (not hidden, read-only or disabled), or -1 (item 16 F2). */
export function firstFocusable(fields) {
  return (fields || []).findIndex((f) => !f.hidden && f.type !== "hidden" && !f.readOnly && !f.disabled);
}

/**
 * How a field's text is cleaned before it is sent (item 16 GF8), the same
 * as the server stores it: names and addresses lose the spaces around them,
 * Wi-Fi names and every secret are sent exactly as typed.
 */
export const FIELD_TRIM = { login_username: "trim", client_name: "trim", hostname: "trim", url: "trim", ssid: "exact", secret: "exact" };
export function cleanField(kind, s) { return FIELD_TRIM[kind] === "trim" ? String(s ?? "").trim() : String(s ?? ""); }
/** The sign-in user name as the server looks it up (item 16 F5; api/public.rs). */
export function cleanUsername(s) { return cleanField("login_username", s); }

/**
 * Listening ports that clash (item 16 F14 f; config_schema validate_together):
 * `ports` = {"ha.rtsp_port": 8554, …} as the page shows them, `adminPorts`
 * the admin page's own. Returns {keys, message} (either key's field may
 * show it) or null.
 */
export const PORT_KEYS = [["ha.rtsp_port", "camera stream"], ["stream.plain_port", "unencrypted video"]];
export function portsClash(ports, adminPorts = []) {
  const list = PORT_KEYS.filter(([k]) => Number.isInteger(ports?.[k])).map(([k, what]) => [k, what, ports[k]]);
  for (let i = 0; i < list.length; i++) {
    const [k, what, p] = list[i];
    if (adminPorts.includes(p)) return { keys: [k], message: `Port ${p} is the admin page's` };
    const o = list.slice(i + 1).find((x) => x[2] === p);
    if (o) return { keys: [k, o[0]], message: `The ${what} and ${o[1]} cannot both use port ${p}` };
  }
  return null;
}

/** Named field checks (`data-check` on a field) beyond what its attributes say. */
export const FIELD_CHECKS = {
  ssid: ssidProblem,
  psk: (v) => wifiPskProblem(v, true),
  client: (v) => (clientUsername(v) ? "" : "At least 2 letters, digits or . _ - (other characters become -)"),
  folder: folderNameProblem,
  fwnote: fwNoteProblem,
  mac: macProblem,
};

/** Why a Wake-on-LAN address is refused, or "" (item 16 F14 c; the server's power.rs parse_mac). Empty: not set. */
export function macProblem(v) {
  const s = String(v ?? "").trim();
  if (!s) return "";
  const hex = s.replace(/[:-]/g, "");
  if (hex.length !== 12 || !/^[0-9A-Fa-f]+$/.test(hex) || (/[:-]/.test(s) && s.length !== 17)) return "Six pairs of hex digits, like 00:1a:2b:3c:4d:5e (or with - or none)";
  const b = hex.match(/../g).map((x) => parseInt(x, 16));
  return b.every((x) => x === 0) || b[0] & 1 ? "Not a network card's address (all zero, broadcast or multicast)" : "";
}

/** Why a new folder's name is refused, or "" (item 16 F7; the server's files_mkdir rule). */
export function folderNameProblem(v) {
  const n = String(v ?? "").trim();
  if (!n) return "Required";
  if (n === "." || n === "..") return "Not . or ..";
  return /[\/\0]/.test(n) ? "One folder name, without \"/\"" : "";
}

/**
 * Why a network share is refused, as {name, message} for the field, or
 * null (item 16 F14 b; the same rules as the server's shares.rs validate,
 * pinned by one case table in both). `v` = the dialog's values.
 */
export const SHARE_VERSIONS = { nfs: ["3", "4", "4.1", "4.2"], smb: ["2.1", "3.0", "3.1.1"] };
export function shareProblem(v) {
  const ok = (s, extra) => [...s].every((c) => /[A-Za-z0-9]/.test(c) || extra.includes(c));
  const name = v.share_name ?? "", server = String(v.server ?? "").trim(), path = String(v.path ?? "").trim(), kind = v.kind;
  if (!/^[a-z0-9]{1,16}$/.test(name)) return { name: "share_name", message: "1 to 16 lowercase letters or digits" };
  if (!server || server.length > 253 || !ok(server, ".-:[]") || server.startsWith("-")) return { name: "server", message: "A host name or IP address (letters, digits and . - : [ ])" };
  if (kind === "nfs") {
    if (!path.startsWith("/") || path.length > 255 || !ok(path, "/._-") || path.includes("..")) return { name: "path", message: "Starts with /, then letters, digits and / . _ - only" };
  } else {
    const p = path.replace(/^\/+|\/+$/g, "");
    if (!p || p.length > 255 || !ok(p, "/._- $") || p.includes("..")) return { name: "path", message: "A share name, optionally /sub-folder (letters, digits, space . _ - $)" };
    const user = String(v.share_login ?? "").trim(), dom = String(v.domain ?? "").trim();
    if (user.length > 64 || (user && !ok(user, "._-@"))) return { name: "share_login", message: "Letters, digits and . _ - @ (a DOMAIN\\user form is refused: put the domain in its own field)" };
    if (dom.length > 64 || (dom && !ok(dom, "._-"))) return { name: "domain", message: "Letters, digits and . _ - (up to 64)" };
  }
  const version = v.version || "";
  if (version && !(SHARE_VERSIONS[kind] || []).includes(version)) return { name: "version", message: `One of ${(SHARE_VERSIONS[kind] || []).join(", ")}` };
  if (v.encrypt && (kind === "nfs" || version === "2.1")) return { name: "encrypt", message: "Encryption needs an SMB 3 share" };
  return null;
}

/**
 * What is wrong with one form field, or "" (item 16 F15). `f` carries the
 * field's own attributes: {type, value, checked, required, min, max, step,
 * minlength, maxlength, maxbytes (data-maxbytes), pattern, hint (data-rule),
 * check (data-check)}. The messages are fixed and name the limit; a
 * pattern is explained by its hint, never shown as the expression.
 */
export function fieldProblem(f) {
  const t = f.type || "text";
  if (["hidden", "submit", "button", "reset", "file", "radio"].includes(t)) return "";
  if (t === "checkbox") return f.required && !f.checked ? "Tick this box to go on" : "";
  const v = String(f.value ?? "");
  if (v.trim() === "") return f.required ? "Required" : "";
  const has = (a) => a !== undefined && a !== null && a !== "";
  if (t === "number") {
    if (!/^[+-]?(\d+\.?\d*|\.\d+)$/.test(v.trim())) return "Enter a number";
    const n = Number(v);
    const step = has(f.step) ? String(f.step) : "1";
    if (step !== "any" && Number.isInteger(Number(step)) && !Number.isInteger(n)) return "Enter a whole number";
    if (has(f.min) && n < Number(f.min)) return `At least ${f.min}`;
    if (has(f.max) && n > Number(f.max)) return `At most ${f.max}`;
    const base = has(f.min) ? Number(f.min) : 0;
    if (step !== "any" && Number(step) > 1 && (n - base) % Number(step) !== 0) return `Use steps of ${step} from ${base}`;
  }
  if (has(f.minlength) && v.length < Number(f.minlength)) return `At least ${f.minlength} characters`;
  if (has(f.maxlength) && v.length > Number(f.maxlength)) return `At most ${f.maxlength} characters`;
  if (has(f.maxbytes) && utf8Len(v) > Number(f.maxbytes)) return `At most ${f.maxbytes} bytes (this is ${utf8Len(v)}, accented letters and emoji count 2–4)`;
  if (has(f.pattern)) {
    let ok = true;
    try { ok = new RegExp(`^(?:${f.pattern})$`, "u").test(v); } catch { ok = true; }
    if (!ok) return f.hint || "Use the form the label shows";
  }
  const check = f.check && FIELD_CHECKS[f.check];
  return check ? check(v) : "";
}

/** Every problem of a form, in field order: [{index, id, message}].
 *  Disabled, hidden and partner (data-no-value) fields are skipped. */
export function validateForm(fields) {
  return (fields || [])
    .map((f, index) => ({ index, id: f.id || f.name || "", message: f.disabled || f.hidden || f.noValue ? "" : fieldProblem(f) }))
    .filter((e) => e.message);
}

export function capabilityNote(cap) { return cap && cap.present === false ? `Not available on this hardware: ${cap.reason}` : ""; }

export const PICTURE_MODES = ["stretch", "fit", "fill"];
export function pictureMode(saved) { return PICTURE_MODES.includes(saved) ? saved : "stretch"; }

/** A page position → a position on the source's screen, 0..1 each way,
 *  clamped so the bars and the area around the picture reach the edges. */
export function pointOnPicture(box, w, h, clientX, clientY, mode = "fit") {
  const p = pictureBox(box, w, h, mode);
  // An element with no size yet (full screen opening) gives 0/0: 0, never NaN (sent as null).
  const clamp = (n) => (n > 0 ? Math.min(1, n) : 0);
  return { x: clamp((clientX - p.left) / p.width), y: clamp((clientY - p.top) / p.height) };
}

// D163: which GitHub button the update card shows for the last check: an update
// when a newer release has a package here, else a reinstall of the release that
// runs; neither while an update is under way.
export function ghButtons(last, busy) {
  return { install: !busy && !!last?.installable, reinstall: !busy && !last?.installable && !!last?.reinstallable };
}

// D275: the firmware that the card offers for a connected Pico, from GitHub and from TapKVM
// itself: "Install", "Reinstall" for the same version, or null. Never an older one, which the
// Pico refuses, and nothing for a board that did not say which firmware it has.
export function picoOffer(pico, packaged, last) {
  const key = (v) => String(v).split(".").map(Number);
  const offer = (v) => {
    if (!pico || !v) return null;
    if (!pico.version) return "Install";
    const [a, b] = [key(v), key(pico.version)];
    const at = a.findIndex((n, i) => n !== b[i]);
    return at < 0 ? "Reinstall" : a[at] > b[at] ? "Install" : null;
  };
  const file = { "Pico": "pico", "Pico 2": "pico2" }[pico?.board];
  return { newest: offer(last?.firmware?.[file] && last.latest), packaged: offer(packaged) };
}

// D224: does apt or dnf know the version that runs? After an update package, TapKVM
// installs the package of that version too.
export function packageRecord(p, running) {
  const has = `${p.manager} has ${p.version || "?"} on record`;
  if (p.in_step) return `${has}: up to date`;
  if (p.running) return `${has}. TapKVM ${running} is on its way to ${p.manager} now`;
  if (p.held) return `${has}, on hold (apt-mark hold). TapKVM ${running} runs`;
  return `${has}. TapKVM ${running} runs, and its package follows at the next daily look for updates${p.note ? ` (last try: ${p.note})` : ""}`;
}

// D159: the remote access form. Off, it turns remote access on; on, it replaces
// the token. No form without the helper or where cloudflared can't run.
export function tunnelForm(r) {
  const h = r?.helper;
  if (!h || h.available === false) return { show: false, button: "", token: "" };
  return r.enabled
    ? { show: true, button: "Replace token", token: "A new token from Cloudflare, to replace the current one" }
    : { show: true, button: "Turn on", token: "The tunnel's token from Cloudflare" };
}

// D159: the state of remote access: the class and the words of its chip. `off`: show "Turn
// remote access off". Also when the setting is off and the helper still has a token, after a
// reset or a restore: else nothing on the page stops that tunnel. While remote access is
// being turned on (`task`), the token is there before the setting, and it is not left over.
export function tunnelState(r) {
  const h = r?.helper;
  if (r?.task && !r.enabled) return { cls: "", text: "turning on", off: false };
  const left = !!h?.configured && !r?.enabled;
  const s = (cls, text) => ({ cls, text, off: !!r?.enabled || left });
  if (!h) return s("", "root helper not running");
  if (left) return s("warn", "off, but the tunnel still has a token");
  if (h.available === false) return s("", "not available on this CPU");
  if (!r.enabled) return s("", "off");
  if (h.foreign_routes?.length) return s("err", "unknown route from Cloudflare");
  if (h.connected) return s("ok", "connected");
  if (!h.running) return s("warn", "not running");
  return h.connected === false ? s("warn", "connecting") : s("", "running");
}

// D185: the switch for the admin page over the internet. No switch while remote
// access is off: the page has no way in from the internet then.
export function pageSwitch(r, tunnelOn, mayChange) {
  if (!tunnelOn || !r) return { show: false, button: "", text: "" };
  if (r.locked) {
    return { show: true, button: "", text: "Locked on the device. Only root can unlock it there: sudo tapkvm-server admin tunnel page-on" };
  }
  return {
    show: true,
    button: mayChange ? (r.remote ? "Turn off" : "Turn on") : "",
    text: r.remote
      ? "On. Administrators can open this admin page from the internet with their signed-in TapKVM apps."
      : "Off. This admin page opens only on the local network.",
  };
}

// D185: this page came through a TapKVM app, which holds the sign-in.
export function fromApp(cookies) {
  return /(?:^|;\s*)tapkvm_from_app=1(?:;|$)/.test(cookies || "");
}

// D161: the bell. The count on the button: empty at none, "99+" past 99.
export function bellCount(n) {
  return n > 0 ? (n > 99 ? "99+" : String(n)) : "";
}

// How long ago `ms` was, at `now` (both in ms).
export function agoText(ms, now) {
  const s = Math.max(0, Math.round((now - ms) / 1000));
  if (s < 45) return "just now";
  if (s < 3600) return `${Math.max(1, Math.round(s / 60))} min ago`;
  if (s < 86400) return `${Math.round(s / 3600)} h ago`;
  return `${Math.round(s / 86400)} d ago`;
}

// One bell item: its state word and tone, the line under the title (the step
// while a task runs, its result after), its progress (or null) and who and when.
export function noticeView(n, now) {
  const states = { running: ["Running", "busy"], ok: ["Done", "good"], failed: ["Failed", "bad"], warn: ["Warning", "warn"], error: ["Error", "bad"] };
  const [state, tone] = states[n.state] || [n.state, "info"];
  const detail = n.state === "running" ? (n.step || "") : (n.result || "");
  const who = n.kind === "task" ? n.actor : n.count > 1 ? `${n.count} times` : "";
  return {
    state,
    tone,
    detail,
    progress: n.state === "running" && typeof n.progress === "number" ? n.progress : null,
    meta: [who, agoText(n.updated, now)].filter(Boolean).join(" · "),
  };
}

// A button that started a task shows the task's step while it runs.
export function taskButton(n, label) {
  if (!n.step) return `${label}: working…`;
  return typeof n.progress === "number" ? `${n.step} (${n.progress}%)` : n.step;
}

/** D212: the choices for a capture card, as [value, text]. */
export function cardOptions(card) {
  const text = (m) => m.replace("x", "×").replace("@", ", ") + " Hz";
  const missing = card.mode !== "auto" && !card.modes.includes(card.mode);
  return [["auto", "Automatic (recommended)"],
    ...(missing ? [[card.mode, `${text(card.mode)} (this card does not have it)`]] : []),
    ...card.modes.map((m) => [m, text(m)])];
}

/** Which frames the preview decodes. Each frame needs the one before it, so after one
 *  that is left out, everything waits for the next keyframe. `st` starts as {}.
 *  `f`: key, gen (the video started again), restart, queue (frames that the decoder has). */
export function frameGate(st, f) {
  const lost = st.needKey !== false || f.gen !== st.gen || !!f.restart;
  // A decoder that is behind: leave frames out, or the picture gets older and older.
  const decode = f.key || (!lost && f.queue <= 10);
  return { gen: f.gen, needKey: !decode, decode };
}

/** The pictures above 1080p30 that a browser is asked for, the largest first. */
export const DECODER_SIZES = [
  { width: 3840, height: 2160, fps: 30, codec: "avc1.640033" },
  { width: 2560, height: 1440, fps: 60, codec: "avc1.640033" },
  { width: 1920, height: 1200, fps: 60, codec: "avc1.640032" },
  { width: 1920, height: 1080, fps: 60, codec: "avc1.64002a" },
];

/** The settings to try for a VideoDecoder, in this order. colorSpace is for a stream without
 *  colour data: BT.601, as in the apps. Firefox does not follow it and selects the colours of
 *  such a stream itself. The data in a stream wins over it in each browser, and each encoder
 *  of a PC has this data in its stream. */
export function decoderConfigs(video, software) {
  const colorSpace = { primaries: "smpte170m", transfer: "smpte170m", matrix: "smpte170m", fullRange: false };
  const base = { codec: video.codec, codedWidth: video.width, codedHeight: video.height, colorSpace, optimizeForLatency: true };
  return (software ? ["prefer-software"] : ["prefer-hardware", "no-preference"]).map((h) => ({ ...base, hardwareAcceleration: h }));
}

/** The decoder_info message. `answers`, one for each of DECODER_SIZES: hardware and any
 *  (isConfigSupported with and without hardware), media (mediaCapabilities, or null).
 *  Without a clear yes, and for software, it is 1080p30: every viewer gets that. */
export function decoderInfo(answers, software) {
  const can = (a) => a && (a.media ? (a.hardware || a.any) && a.media.supported && a.media.smooth : a.hardware);
  const at = software ? -1 : DECODER_SIZES.findIndex((_, i) => can(answers[i]));
  const size = DECODER_SIZES[at] || { width: 1920, height: 1080, fps: 30 };
  return { type: "decoder_info", decoder: "WebCodecs", hardware: at >= 0 && !!answers[at].hardware, width: size.width, height: size.height, fps: size.fps };
}

/** The client_info message (D259): `agent` is navigator.userAgent, `asked` is what the decoder was
 *  asked for. A browser does not say which decoder it took. */
export function clientInfo(answers, asked, agent, cores) {
  const best = DECODER_SIZES.find((_, i) => answers[i]?.hardware);
  const how = { "prefer-hardware": "the video hardware", "prefer-software": "software" }[asked] || "any decoder";
  return {
    type: "client_info", app: "Admin page of TapKVM", system: `${agent}${cores ? `, ${cores} processor cores` : ""}`,
    playing: asked ? `WebCodecs: the page asked for ${how}` : "",
    hardware: best ? `Up to ${best.width}×${best.height} at ${best.fps}` : "Not known above 1920×1080 at 30",
  };
}

/** How long a connection was: 45 s, 12 min, 3 h 5 min. */
export const connectionLength = (ms) => {
  const s = Math.max(0, Math.round(ms / 1000)), m = Math.floor(s / 60)
  return m < 1 ? `${s} s` : m < 60 ? `${m} min` : `${Math.floor(m / 60)} h ${m % 60} min`
}

/** The stream_report message of the last ten seconds (D262), the first one after six. `from` is where it starts, or null,
 *  and `c` has the counters: bytes, received, shown, dropped, errors. */
export function streamReport(from, now, share, c, longest = 0) {
  if (!share) return { from: null, report: null };
  if (!from) return { from: { at: now, c, first: true }, report: null };
  const ms = now - from.at;
  if (ms < (from.first ? 6_000 : 10_000)) return { from, report: null };
  const n = (k) => Math.max(0, c[k] - from.c[k]);
  return {
    from: { at: now, c },
    report: {
      type: "stream_report", seconds: ms / 1000, kbps: Math.round(n("bytes") * 8 / ms), received: n("received"), shown: n("shown"),
      dropped: n("dropped"), errors: n("errors"), longest_gap_ms: Math.round(Math.min(longest, ms)), width: c.width || 0, height: c.height || 0,
    },
  };
}

/** A viewer's decoder, for the list of viewers. */
export function decoderText(d) {
  if (!d) return "not known: at most 1080p at 30";
  const how = `${d.hardware ? "hardware" : "software"}${d.name ? ` (${d.name})` : ""}`;
  return d.width && d.height && d.fps ? `${d.width}×${d.height} at ${d.fps}, ${how}` : `at most 1080p at 30, ${how}`;
}

/** The stream that a viewer gets, and why it is the light one. */
export function streamText(v) {
  if (v?.stream !== "light") return "main";
  const why = { decoder: "cannot play the main one", silent: "did not say what it can play", slow: "slow connection" };
  return Object.hasOwn(why, v.stream_reason ?? "") ? `light (${why[v.stream_reason]})` : "light";
}

/** Dashboard: what the second stream does. `null`: it is off. */
export function secondText(input) {
  const l = input?.light;
  if (l) return `${l[0]}×${l[1]} at ${l[2]}, ${(l[3] / 1000).toFixed(1)} Mbps`;
  if (input?.second_ready) return "ready, starts when a viewer needs it";
  return input?.second_note ? `not possible: ${input.second_note}` : null;
}

/** The largest video as [value, text], with what the encoder cannot do now. */
export function maxModeOptions(limit) {
  const r = limit?.on_request || {};
  const list = [["1080p30", "1080p at 30, 720p at 60", true], ["1080p60", "1080p at 60", r.p1080 >= 60], ["1440p60", "1440p at 60", r.p1440 >= 60], ["2160p30", "4K at 30", r.p2160 >= 30]];
  return [["auto", "Automatic (recommended)"], ...list.map(([v, t, ok]) => [v, ok ? t : `${t} (the encoder in use cannot do it)`])];
}

/** The encoders as [value, text]: "" is the config file. */
export function encoderOptions(s) {
  const list = [["auto", "Automatic (recommended)"], ["software", "Software only (processor)"],
    ...(s.encoder_choices || []).map((c) => [c.value, c.label && c.label !== c.value ? `${c.label} (${c.value})` : c.value])];
  // `encoder` of the config file counts until something is selected here.
  const file = s.encoder_config || "auto";
  if (!s.encoder_mode) list.unshift(["", file === "auto" ? "Automatic (not changed)" : `As in the config file (${file})`]);
  else if (!list.some(([v]) => v === s.encoder_mode)) list.push([s.encoder_mode, `${s.encoder_mode} (${s.encoder_testing ? "TapKVM tests it now" : "does not work now"})`]);
  return list;
}

/** What the best level needs from the uplink. Automatic quality keeps 15 % free. */
export function budgetText(ladder, budget) {
  const top = (ladder || [])[0];
  if (!top) return "";
  const need = Math.ceil(top.bitrate_kbps / 0.85 / 100) * 100;
  const n = Math.floor((budget * 0.85) / top.bitrate_kbps);
  return `The best level, ${top.width}×${top.height} at ${top.fps}, needs ${need} kbit/s for each viewer. ` +
    (n ? `The saved budget is enough for ${n} viewer${n === 1 ? "" : "s"}.` : "The saved budget is too low for it, so viewers get a lower level.");
}

/** Dashboard: why the best level is not in use. */
export function levelNote(quality, input) {
  if (input?.slow) return input.slow;
  switch (quality?.held) {
    case "viewer":
      return "A viewer cannot play the best level, or did not say that it can. All viewers get at most 1080p at 30 until it leaves.";
    case "wait": {
      const s = quality.held_s, n = s < 60 ? s : Math.ceil(s / 60);
      return `A viewer ended the best level a short time ago. It can come back in ${n} ${s < 60 ? "second" : "minute"}${n === 1 ? "" : "s"}.`;
    }
    case "rest":
      return "Nobody watches the best level now, so the box makes at most 1080p at 30 to save power. The best level comes back with the first viewer that can play it.";
    default:
      return null;
  }
}
