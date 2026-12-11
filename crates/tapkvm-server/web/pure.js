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
"use strict";

/** Text → safe inside HTML text and quoted attributes. Every piece of data put
 *  into the page with innerHTML goes through this (strict CSP is the second line). */
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

/** Bytes as a short decimal size: 999 B, 1 kB, 1.5 MB, 2.00 GB; "–" for unknown. */
const fmtBytes = (n) => n == null ? "–" : n >= 1e9 ? (n / 1e9).toFixed(2) + " GB" : n >= 1e6 ? (n / 1e6).toFixed(1) + " MB" : n >= 1e3 ? (n / 1e3).toFixed(0) + " kB" : n + " B";

/** Seconds as "2d 3h 4m" (zero parts left out, minutes always shown). */
const fmtDur = (s) => { s = Math.floor(s); const d = Math.floor(s / 86400), h = Math.floor(s % 86400 / 3600), m = Math.floor(s % 3600 / 60); return (d ? d + "d " : "") + (h ? h + "h " : "") + m + "m"; };

/** A package name the Packages card will type into the terminal: nothing a
 *  shell could read as anything but one word (System → Packages, D67). */
const PKG_RE = /^[a-z0-9][a-z0-9+._-]{0,99}$/;

/** Ticked boxes of the permission picker: form values `g:<id>` are groups,
 *  `p:<name>` extra permissions. */
const pickedGroups = (v) => Object.keys(v).filter((k) => k.startsWith("g:") && v[k]).map((k) => Number(k.slice(2)));
const pickedPerms = (v) => Object.keys(v).filter((k) => k.startsWith("p:") && v[k]).map((k) => k.slice(2));

/** Keyboard mapping for remote control (D44). The server and the USB keyboard
 *  it emulates speak physical key codes ("KeyA", "Digit1", US layout). */
const tapkvmKeys = (() => {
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
    if (/^(Enter|Escape|Backspace|Tab|Delete|Insert|Home|End|PageUp|PageDown|Arrow(Up|Down|Left|Right)|F([1-9]|1[0-2]))$/.test(k)) return k;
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
