// Hotspot setup portal (served on http://10.42.0.1 to hotspot clients only).
"use strict";
// The setup page follows the device's light/dark setting (the stylesheet's dark
// styles apply under <html data-theme="dark">, D80).
{
  const mq = window.matchMedia("(prefers-color-scheme: dark)");
  const apply = () => { document.documentElement.dataset.theme = mq.matches ? "dark" : "light"; };
  apply();
  mq.addEventListener("change", apply);
}
const $ = (s) => document.querySelector(s);
const esc = (s) => String(s ?? "").replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

async function call(path, body) {
  const r = await fetch(path, body ? { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify(body) } : {});
  const d = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(d.error || r.statusText);
  return d;
}
function showErr(m) { const e = $("#err"); e.textContent = m || ""; e.classList.toggle("hidden", !m); }
function bars(signal) {
  const n = signal > 75 ? 4 : signal > 50 ? 3 : signal > 25 ? 2 : 1;
  return `<span class="bars">${[1, 2, 3, 4].map((i) => `<i class="${i <= n ? "on" : ""}"></i>`).join("")}</span>`;
}
function pick(ssid) {
  $("#f").classList.remove("hidden");
  $("#ssid").value = ssid;
  $("#pw").value = "";
  $("#pw").focus();
}
function render(nets) {
  $("#nets").innerHTML = nets.length
    ? nets.map((n) => `<div class="net" data-ssid="${esc(n.ssid)}">${bars(n.signal)}<span class="ssid">${esc(n.ssid)}</span><span class="muted">${esc(n.security)}</span></div>`).join("")
    : `<p class="muted">No networks found. Try Rescan.</p>`;
  document.querySelectorAll(".net").forEach((d) => d.addEventListener("click", () => {
    document.querySelectorAll(".net").forEach((x) => x.classList.remove("sel"));
    d.classList.add("sel");
    pick(d.dataset.ssid);
  }));
}
async function load() {
  try {
    const s = await call("/api/setup/status");
    if (s.server_name) { $("#srv").textContent = `Connect "${s.server_name}" to your Wi-Fi network.`; $("#done-host").textContent = s.server_name; $("#done-host2").textContent = s.server_name; }
    showErr(s.last_error);
    render(s.networks || []);
  } catch (e) { showErr(e.message); }
}
$("#rescan").addEventListener("click", async () => {
  $("#rescan").disabled = true;
  $("#nets").innerHTML = `<p class="muted">Scanning… (the hotspot is briefly off; rejoin it if your phone disconnects)</p>`;
  try { render((await call("/api/setup/scan", {})).networks || []); } catch (e) { showErr(`${e.message}: rejoin the hotspot and reload this page.`); }
  $("#rescan").disabled = false;
});
$("#manual").addEventListener("click", (e) => { e.preventDefault(); pick(""); $("#ssid").focus(); });
// After Connect: ask for the status every 5 s. While the box joins, its
// hotspot is off and requests fail (not an error); if the join fails, the
// hotspot comes back with the error, and the form is shown again.
let followTimer = null;
function followConnect() {
  clearTimeout(followTimer);
  let away = false;
  const tick = async () => {
    let s = null;
    try { s = await call("/api/setup/status"); } catch { away = true; }
    if (s && s.connecting) away = true;
    if (s && away && !s.connecting && s.mode === "hotspot" && s.last_error) {
      showErr(s.last_error);
      render(s.networks || []);
      $("#done").classList.add("hidden");
      $("#f").classList.remove("hidden");
      return;
    }
    followTimer = setTimeout(tick, 5000);
  };
  followTimer = setTimeout(tick, 5000);
}
$("#f").addEventListener("submit", async (e) => {
  e.preventDefault();
  const btn = $("#f button[type=submit]");
  if (btn.disabled) return;
  const pw = $("#pw").value;
  // Checked here, not by the browser's own pop-ups (the form is novalidate).
  if (!$("#ssid").value.trim()) { showErr("Enter the network name."); $("#ssid").focus(); return; }
  if (pw && (pw.length < 8 || pw.length > 63)) { showErr("Wi-Fi passwords are 8–63 characters."); return; }
  btn.disabled = true;
  try {
    await call("/api/setup/connect", { ssid: $("#ssid").value, password: pw || null });
    showErr("");
    $("#done-ssid").textContent = $("#ssid").value;
    $("#done").classList.remove("hidden");
    $("#f").classList.add("hidden");
    followConnect();
  } catch (err) { showErr(err.message); } finally { btn.disabled = false; }
});
load();
