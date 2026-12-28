// TapKVM live preview: WebSocket + WebCodecs (DECISIONS.md D2).
// Implements the client side of docs/PROTOCOL.md, so it doubles as a reference
// for the iOS/Android apps:
//   hello -> auth{token} -> auth_ok, config, status -> binary media frames.
// Video: H.264 Annex-B access units -> VideoDecoder (no `description` = Annex-B).
// Audio: Opus packets -> AudioDecoder -> scheduled AudioBufferSources.
// When the input is not locked we keep the last frame on the canvas and show
// a "buffering / no signal" overlay; audio is paused (D8).
"use strict";

(() => {
  const $ = (s) => document.querySelector(s);
  const HEADER = 16;
  let ws = null, vdec = null, adec = null, actx = null;
  let wantAudio = true, gate = {}, vcfg = null, acfg = null, status = null, audioSt = null;
  let frames = 0, bytes = 0, lastStats = performance.now(), statsTimer = null;

  const canvas = () => $("#pv-canvas");
  // Stretch, fit or fill (D133): chosen above the picture, kept in this browser.
  let scaleMode = pictureMode(localStorage.getItem("tapkvm.pv.scale"));
  function applyScale() {
    const pl = canvas()?.parentElement; if (!pl) return;
    for (const m of PICTURE_MODES) pl.classList.toggle(`pic-${m}`, m === scaleMode);
    const sel = $("#pv-scale"); if (sel) sel.value = scaleMode;
  }
  function overlay(html) {
    const o = $("#pv-overlay");
    if (!html) { o.classList.add("hidden"); return; }
    o.innerHTML = html;
    o.classList.remove("hidden");
    $("#pv-hint")?.classList.add("hidden"); // a full message replaces the bar below
  }
  function badges() {
    const b = [];
    // What the HDMI source sends now (from the page's status poll), next to
    // what viewers get: a change at the source shows here within seconds.
    const src = typeof state !== "undefined" ? state.status?.input?.source : null;
    if (src) b.push(`HDMI in ${src[0]}×${src[1]} @ ${src[2]} Hz`);
    if (vcfg) b.push(`${vcfg.width}×${vcfg.height}@${vcfg.fps}`, `${(vcfg.bitrate_kbps / 1000).toFixed(1)} Mbps`);
    if (status) {
      if (status.audio !== "active") b.push(status.audio === "unavailable" ? "No audio" : `audio ${status.audio}`);
      b.push(`${status.viewers} viewer${status.viewers === 1 ? "" : "s"}`);
    }
    $("#pv-badges").innerHTML = b.map((x) => `<span>${esc(x)}</span>`).join("");
  }
  document.addEventListener("tapkvm-status", badges);
  function applyStatus() {
    badges();
    if (!status) return;
    // The server's diagnosis (D95), e.g. "the source sends a black picture".
    const hint = status.hint ? String(status.hint) : "";
    const band = $("#pv-hint");
    if (status.input === "locked") {
      overlay(null);
      // Locked but flat: say so in the bar below the picture.
      band.textContent = hint;
      band.classList.toggle("hidden", !hint);
      return;
    }
    band.classList.add("hidden");
    if (status.input === "unstable") overlay(`<div class="spinner"></div><div>Buffering…</div>`);
    else if (status.input === "starting") overlay(`<div class="spinner"></div><div>Starting stream…</div>`);
    else overlay(hint ? `<div>No picture</div><div class="mt-2 max-w-xl text-sm">${esc(hint)}</div>` : `<div class="spinner"></div><div>No HDMI signal: waiting for the source</div>`);
  }

  // Video decoding (1.6.0): automatic, or software when the graphics driver shows a
  // wrong picture. Kept in this browser.
  let software = localStorage.getItem("tapkvm.pv.dec") === "software";
  const supported = async (c) => { try { return (await VideoDecoder.isConfigSupported(c)).supported === true; } catch { return false; } };
  // Pick the first decoder config the browser supports (hardware if possible).
  async function pickConfig(video) {
    const note = $("#pv-dec-note"); if (note) note.textContent = "";
    for (const c of decoderConfigs(video, software)) if (await supported(c)) return c;
    if (!software) return null;
    if (note) note.textContent = "This browser has no software decoder for this video. The preview uses Automatic.";
    for (const c of decoderConfigs(video, false)) if (await supported(c)) return c;
    return null;
  }
  // What this browser can play: more than 1080p at 30 comes only after it says so.
  async function askBrowser(v) {
    const [hw, any] = decoderConfigs(v, false);
    let media = null;
    try {
      const video = { contentType: `video/mp4; codecs="${v.codec}"`, width: v.width, height: v.height, framerate: v.fps, bitrate: 20000000 };
      if (navigator.mediaCapabilities) media = await navigator.mediaCapabilities.decodingInfo({ type: "file", video });
    } catch { /* an old browser: WebCodecs alone decides */ }
    return { hardware: await supported(hw), any: await supported(any), media };
  }
  async function sendDecoder() {
    const sock = ws;
    if (!sock) return;
    const answers = software ? [] : await Promise.all(DECODER_SIZES.map(askBrowser));
    if (ws === sock) send(decoderInfo(answers, software));
  }

  let decErrors = [], gotFrame = false;
  /** The first decoded picture: there is something to save now (P-A10). */
  function firstFrame() {
    if (gotFrame) return;
    gotFrame = true;
    const n = $("#pv-snap"); if (n) n.disabled = false;
  }
  let setups = 0;
  async function setupVideo(cfg) {
    vcfg = cfg;
    const mine = ++setups;
    if (vdec && vdec.state !== "closed") vdec.close();
    vdec = null;
    const conf = await pickConfig(cfg);
    if (mine !== setups) return; // a newer picture size or setting came meanwhile
    if (!conf) { overlay(`<div>This browser cannot decode ${esc(cfg.codec)}</div>`); return; }
    const dec = new VideoDecoder({
      output: (frame) => {
        const c = canvas();
        if (c.width !== frame.displayWidth || c.height !== frame.displayHeight) {
          c.width = frame.displayWidth; c.height = frame.displayHeight;
        }
        c.getContext("2d").drawImage(frame, 0, 0);
        frame.close();
        frames++;
        firstFrame();
      },
      error: (e) => {
        // Recreate the decoder, but never in a tight loop.
        console.warn("video decoder error", e);
        const now = performance.now();
        decErrors = decErrors.filter((t) => now - t < 10000).concat(now);
        gate = {};
        if (decErrors.length > 5) { overlay(`<div>Video decoder keeps failing: ${esc(e)}</div>`); return; }
        setTimeout(() => { if (ws && vcfg) setupVideo(vcfg); }, 300 * decErrors.length);
      },
    });
    dec.configure(conf);
    vdec = dec;
    gate = {};
  }

  function setupAudio(cfg) {
    acfg = cfg;
    audioSt = null; // a new audio stream starts with a fresh buffer
    if (!wantAudio || !cfg || typeof AudioDecoder === "undefined") return;
    if (adec && adec.state !== "closed") adec.close();
    actx = actx || new AudioContext({ sampleRate: 48000, latencyHint: "interactive" });
    adec = new AudioDecoder({
      output: (data) => {
        const n = data.numberOfFrames, ch = data.numberOfChannels;
        const buf = actx.createBuffer(ch, n, data.sampleRate);
        for (let c = 0; c < ch; c++) {
          const arr = new Float32Array(n);
          data.copyTo(arr, { planeIndex: c, format: "f32-planar" });
          buf.copyToChannel(arr, c);
        }
        data.close();
        // Adaptive jitter buffer with a fade after a dropout (pure.js, D134).
        const plan = audioSchedule(audioSt, actx.currentTime, buf.duration);
        audioSt = plan.st;
        const src = actx.createBufferSource();
        src.buffer = buf;
        if (plan.fade) {
          const g = actx.createGain();
          g.gain.setValueAtTime(0, plan.at);
          g.gain.linearRampToValueAtTime(1, plan.at + Math.min(0.01, buf.duration));
          src.connect(g).connect(actx.destination);
        } else {
          src.connect(actx.destination);
        }
        src.start(plan.at);
      },
      error: (e) => console.warn("audio decoder error", e),
    });
    adec.configure({ codec: "opus", sampleRate: cfg.sample_rate, numberOfChannels: cfg.channels });
  }

  function onBinary(buf) {
    const dv = new DataView(buf);
    if (buf.byteLength < HEADER || dv.getUint8(0) !== 0x58 || dv.getUint8(1) !== 0x56) return;
    const kind = dv.getUint8(3), flags = dv.getUint8(4), gen = dv.getUint16(6);
    const pts = Number(dv.getBigUint64(8));
    const data = new Uint8Array(buf, HEADER);
    bytes += buf.byteLength;
    if (kind === 1) {
      if (!vdec || vdec.state !== "configured") return;
      const key = (flags & 1) !== 0;
      gate = frameGate(gate, { key, gen, restart: (flags & 4) !== 0, queue: vdec.decodeQueueSize });
      if (!gate.decode) return;
      vdec.decode(new EncodedVideoChunk({ type: key ? "key" : "delta", timestamp: pts, data }));
    } else if (kind === 2) {
      if (!adec || adec.state !== "configured" || !status || status.input !== "locked") return;
      adec.decode(new EncodedAudioChunk({ type: "key", timestamp: pts, data }));
    }
  }

  function onControl(m) {
    switch (m.type) {
      case "hello":
        ws.send(JSON.stringify({ type: "auth", token: ws._token }));
        break;
      case "auth_ok":
        sendDecoder();
        break;
      case "auth_error":
        ws._reason = `Authentication failed: ${m.reason}`;
        overlay(`<div>${esc(ws._reason)}</div>`);
        break;
      case "config":
        if (m.video && (!vcfg || m.video.codec !== vcfg.codec || m.video.width !== vcfg.width || m.video.height !== vcfg.height)) setupVideo(m.video);
        else if (m.video) vcfg = m.video;
        if (m.audio && JSON.stringify(m.audio) !== JSON.stringify(acfg)) setupAudio(m.audio);
        badges();
        break;
      case "status":
        status = m;
        window.tapkvmSyncAudio?.(m.audio);
        applyStatus();
        break;
      case "ping":
        ws.send(JSON.stringify({ type: "pong", t: m.t }));
        break;
      case "kicked":
        ws._reason = `Disconnected: ${m.reason}`;
        overlay(`<div>${esc(ws._reason)}</div>`);
        break;
      case "kvm_state":
        kvmState(m);
        break;
      case "kvm_typed": {
        // Answer to "Send text", paste or a macro (D73).
        const el = $("#kvm-status");
        if (el) el.textContent = m.error ? `Not typed: ${m.error}` : m.skipped ? `Typed, except what the source's keyboard layout has no key for: ${[...m.skipped].join(" ")}` : "";
        break;
      }
    }
  }

  // ------------------------------------------------ remote keyboard/mouse (D44)
  // While "in control", pointer and key events on the preview go to the HDMI
  // source through the box's USB keyboard/mouse. Positions are sent as fractions
  // of the picture, so they don't depend on the canvas size on screen.
  let kvm = { you: false, mode: "absolute" }, pend = null, raf = 0, btns = 0;
  // Every key but Esc to the source while in full screen and in control (D142).
  const fsKeys = fullScreenKeys(navigator.keyboard);
  // Leaving full screen gives back control taken there (D133, D142).
  const fsControl = fullScreenControl(() => send({ type: "kvm_release" }));
  const send = (o) => { if (ws && ws.readyState === 1) ws.send(JSON.stringify(o)); };
  function kvmState(m) {
    kvm = m;
    const bar = $("#kvm-bar"); if (!bar) return;
    bar.classList.toggle("hidden", !m.available && !m.controller);
    $("#kvm-take").classList.toggle("hidden", m.you);
    $("#kvm-take").textContent = m.controller && !m.you ? `Take over from ${m.controller}` : "Take control";
    $("#kvm-take").disabled = !m.available;
    $("#kvm-release").classList.toggle("hidden", !m.you);
    fsSync();
    fsKeys.update(Boolean(document.fullscreenElement), m.you);
    fsControl.update(Boolean(document.fullscreenElement), m.you);
    $("#kvm-rehome").classList.toggle("hidden", !m.you || m.mode !== "relative");
    const st = m.you ? "You are controlling: click and type on the picture." : m.controller ? `${m.controller} is controlling.` : "";
    $("#kvm-status").textContent = [st, m.note || ""].filter(Boolean).join(" ");
    canvas().style.cursor = m.you ? "crosshair" : "";
    // No page scrolling/zooming under the finger while controlling (touch drags).
    canvas().style.touchAction = m.you ? "none" : "";
    $("#kvm-touch").classList.toggle("hidden", !m.you);
    $("#kvm-lock-hint").classList.toggle("hidden", !(m.you && m.mode === "relative") || document.pointerLockElement === canvas());
    $("#kvm-abs-hint")?.classList.toggle("hidden", !(m.you && m.mode === "absolute"));
    if (!m.you && document.pointerLockElement === canvas()) document.exitPointerLock();
    if (!m.you) { btns = 0; touch = null; }
    gamepadWatch();
    held.clear(); sticky.clear(); // the server releases every key on take, release and take-over
    modsShow();
  }
  // D98: measured on the picture itself, not its element: the picture is
  // letterboxed when the element has another shape (full screen, phones).
  function pos(e) {
    const c = canvas();
    return pointOnPicture(c.getBoundingClientRect(), c.width, c.height, e.clientX, e.clientY, scaleMode);
  }
  // Every pointer message goes through here; `last` is where the pointer is now
  // (the gamepad continues from it).
  let last = { x: 0.5, y: 0.5 };
  const ptr = (p, buttons, wheel = 0) => { last = p; return { type: "kvm_pointer", x: p.x, y: p.y, buttons, wheel }; };
  // Pointer capture can throw (pointer already gone, some browsers): never let it break a gesture.
  const capture = (e) => { try { canvas().setPointerCapture(e.pointerId); } catch { /* not essential */ } };
  // Hover moves go out at most once per frame (only the last position matters).
  // While a button or finger is down every move goes out at once, in order: the
  // shape of a drag or a drawn unlock pattern must not be cut short (frames are
  // throttled when the page is busy or in the background). The server fills in
  // the path between samples. Presses, releases and wheel steps go out at once.
  function move(m) {
    if (m.buttons) { now(m); return; }
    pend = m;
    if (!raf) raf = requestAnimationFrame(() => { raf = 0; if (pend) send(pend); pend = null; });
  }
  function now(m) { pend = null; send(m); }
  // Relative mouse mode with a real mouse: click the picture to lock the
  // pointer, then every movement goes to the source as-is (kvm_move), like a
  // mouse plugged into it; the source's own acceleration applies. Esc unlocks
  // (the browser's rule). Movements are summed per frame, never dropped.
  const locked = () => document.pointerLockElement === canvas();
  let acc = { dx: 0, dy: 0 }, accRaf = 0;
  function sendMove(buttons, wheel = 0) {
    if (accRaf) { cancelAnimationFrame(accRaf); accRaf = 0; }
    const c = canvas(), r = pictureBox(c.getBoundingClientRect(), c.width, c.height, scaleMode);
    // Page pixels → picture pixels, each way: a stretched picture has two scales.
    const kx = r.width ? c.width / r.width : 1, ky = r.height ? c.height / r.height : 1;
    const dx = Math.round(acc.dx * kx), dy = Math.round(acc.dy * ky);
    acc.dx -= dx / kx; acc.dy -= dy / ky;
    const clamp = (n) => Math.max(-32768, Math.min(32767, n));
    send({ type: "kvm_move", dx: clamp(dx), dy: clamp(dy), buttons, wheel });
  }
  function lockedPointer(e, wheel) {
    acc.dx += e.movementX || 0; acc.dy += e.movementY || 0;
    const b = e.type === "pointercancel" ? 0 : (e.buttons ?? 0) & 7;
    if (e.type === "pointermove" && !wheel && b === btns) {
      if (!accRaf) accRaf = requestAnimationFrame(() => { accRaf = 0; sendMove(btns | gpButtons); });
      return;
    }
    btns = b;
    sendMove(btns | gpButtons, wheel);
  }
  function pointer(e, wheel = 0) {
    if (!kvm.you) return;
    e.preventDefault();
    if (e.pointerType === "touch") return touchPointer(e);
    if (kvm.mode === "relative") {
      if (locked()) return lockedPointer(e, wheel);
      if (e.type === "pointerdown" && canvas().requestPointerLock) {
        // This click only captures the mouse; it isn't sent to the source.
        try { canvas().requestPointerLock({ unadjustedMovement: true })?.catch?.(() => canvas().requestPointerLock()); } catch { canvas().requestPointerLock(); }
        return;
      }
    }
    // Keep receiving the drag when it leaves the picture (positions clamp to the edge).
    if (e.type === "pointerdown") capture(e);
    btns = e.type === "pointercancel" ? 0 : e.buttons & 7;
    const p = ptr(pos(e), btns | gpButtons, wheel);
    if (e.type !== "pointermove" || wheel) now(p);
    else move(p);
  }
  // Touch (phones, tablets): tap = left click; touch and move = press at the
  // starting point and drag (draw an unlock pattern); hold still 0.6 s =
  // right-click (the DVR menu). A second finger is ignored.
  const LONG_PRESS_MS = 600, SLOP_PX = 10;
  let touch = null;
  function touchPointer(e) {
    const p = pos(e);
    if (e.type === "pointerdown") {
      if (touch) return;
      capture(e);
      touch = { id: e.pointerId, cx: e.clientX, cy: e.clientY, p, state: "pending" };
      now(ptr(p, 0)); // move there first, nothing pressed yet
      touch.timer = setTimeout(() => {
        if (!touch || touch.state !== "pending") return;
        touch.state = "done";
        now(ptr(touch.p, 2)); now(ptr(touch.p, 0));
        navigator.vibrate?.(30);
      }, LONG_PRESS_MS);
      return;
    }
    if (!touch || e.pointerId !== touch.id) return;
    if (e.type === "pointermove") {
      if (touch.state === "pending" && Math.hypot(e.clientX - touch.cx, e.clientY - touch.cy) > SLOP_PX) {
        clearTimeout(touch.timer);
        touch.state = "drag";
        now(ptr(touch.p, 1)); // press where the finger went down
      }
      if (touch.state === "drag") move(ptr(p, 1));
      return;
    }
    // pointerup / pointercancel
    clearTimeout(touch.timer);
    if (touch.state === "pending") { now(ptr(touch.p, 1)); now(ptr(touch.p, 0)); } // tap
    else if (touch.state === "drag") now(ptr(p, 0)); // let go where the finger lifted
    touch = null;
  }
  // Modifiers are also read from each key event's flags: a browser may deliver
  // Shift+A without a separate Shift press (e.g. Shift was held before this page
  // had focus), and the source must still see Shift.
  const MODS = [["shiftKey", "Shift"], ["ctrlKey", "Control"], ["altKey", "Alt"], ["metaKey", "Meta"]];
  const held = new Set(); // codes we told the server are down
  const sticky = new Set(); // modifiers latched with the Ctrl/Alt/Shift/Win buttons
  const key = (code, down) => { if (down) held.add(code); else held.delete(code); send({ type: "kvm_key", code, down }); };
  // Event → physical key code, character → key: pure.js (tested from cargo).
  const { codeOf } = tapkvmKeys;
  function keys(e) {
    const hidden = document.querySelector('[data-page="preview"]').classList.contains("hidden");
    // A key that was down before the dialog opened still goes up on the source.
    const dialog = document.querySelector("dialog[open]") && !held.has(codeOf(e));
    if (!shouldForwardKey(kvm, hidden, e.target?.tagName, dialog)) return;
    e.preventDefault();
    if (e.type === "keydown" && e.repeat) return;
    const down = e.type === "keydown";
    const code = codeOf(e);
    if (!code) return;
    if (!MODS.some(([, m]) => code.startsWith(m))) {
      for (const [flag, m] of MODS) {
        const ours = [`${m}Left`, `${m}Right`].filter((c) => held.has(c) && !sticky.has(c));
        if (e[flag] && !ours.length) key(`${m}Left`, true);
        if (!e[flag]) ours.forEach((c) => key(c, false));
      }
    }
    key(code, down);
  }
  // Gamepads / joysticks (Gamepad API: USB or Bluetooth Xbox, PlayStation and
  // other "standard mapping" pads; works in Chrome, Edge, Firefox, Safari).
  // There is no gamepad event for sticks, so while someone controls the source
  // and a pad is connected the pad is polled at 60 Hz (nothing runs otherwise).
  // A timer, not requestAnimationFrame: browsers pause or slow animation frames
  // when the page isn't being painted (occluded window, power saving), which
  // lost drags and even button releases in testing. The pad drives the same messages as the mouse and keyboard:
  //   left stick   → pointer (speed grows with the push, squared for precision)
  //   hold RT      → slow pointer          A / Cross → left button (hold = drag)
  //   B / Circle   → right button          X / Square, Start → Enter
  //   Y / Triangle, Back → Esc             D-pad → arrow keys
  //   LB / RB, right stick → wheel (repeats while held)
  // Button numbers are the W3C "standard" layout; pads without it (mapping "")
  // still get the stick, A/B and the D-pad on most drivers.
  const GP = {
    DEAD: 0.18, SPEED: 0.9, SLOW: 0.25, WHEEL_MS: 140,
    MOUSE: { 0: 1, 1: 2 }, // button index → HID button bit (left, right)
    KEYS: { 2: "Enter", 9: "Enter", 3: "Escape", 8: "Escape", 12: "ArrowUp", 13: "ArrowDown", 14: "ArrowLeft", 15: "ArrowRight" },
  };
  let gpTimer = 0, gpPrev = {}, gpT = 0, gpWheelT = 0, gpButtons = 0;
  const pads = () => [...(navigator.getGamepads ? navigator.getGamepads() : [])].filter((g) => g && g.connected);
  // Stick value with a dead zone, rescaled to 0..1 and squared (fine control near the centre).
  const axis = (v) => { const a = Math.abs(v); if (a < GP.DEAD) return 0; const s = (a - GP.DEAD) / (1 - GP.DEAD); return Math.sign(v) * s * s; };
  const pressed = (g, i) => !!(g.buttons[i] && (g.buttons[i].pressed || g.buttons[i].value > 0.5));
  function gamepadWatch() {
    const want = kvm.you && pads().length > 0;
    if (want && !gpTimer) { gpT = performance.now(); gpTimer = setInterval(gamepadTick, 16); }
    if (!want && gpTimer) { clearInterval(gpTimer); gpTimer = 0; gamepadReleaseAll(); }
    const n = pads();
    const note = $("#kvm-pad");
    if (note) { note.textContent = n.length ? `Gamepad: ${n[0].id.replace(/\s*\(.*$/, "")}` : ""; note.classList.toggle("hidden", !n.length); }
  }
  function gamepadReleaseAll() {
    for (const k of Object.keys(gpPrev)) if (gpPrev[k] && GP.KEYS[k]) key(GP.KEYS[k], false);
    if (gpButtons) { gpButtons = 0; now(ptr(last, btns)); }
    gpPrev = {};
  }
  function gamepadTick() {
    const t = performance.now();
    const g = pads()[0];
    if (!kvm.you || !g) { clearInterval(gpTimer); gpTimer = 0; gamepadReleaseAll(); return; }
    const dt = Math.min(0.1, (t - gpT) / 1000); gpT = t;
    // Buttons: edges only, so holding A drags instead of clicking repeatedly.
    let b = 0;
    for (const [i, bit] of Object.entries(GP.MOUSE)) if (pressed(g, +i)) b |= bit;
    for (const [i, code] of Object.entries(GP.KEYS)) {
      const p = pressed(g, +i);
      if (p !== !!gpPrev[i]) key(code, p);
      gpPrev[i] = p;
    }
    // Pointer: velocity in picture widths per second.
    const speed = GP.SPEED * (pressed(g, 7) ? GP.SLOW : 1);
    const dx = axis(g.axes[0] || 0) * speed * dt, dy = axis(g.axes[1] || 0) * speed * dt;
    const moved = dx || dy;
    const p = moved ? { x: Math.min(1, Math.max(0, last.x + dx)), y: Math.min(1, Math.max(0, last.y + dy)) } : last;
    const all = b | btns;
    if (b !== gpButtons) { gpButtons = b; now(ptr(p, all)); }
    else if (moved) move(ptr(p, all));
    // Wheel: shoulder buttons or the right stick, repeating while held.
    const w = pressed(g, 4) ? 1 : pressed(g, 5) ? -1 : axis(-(g.axes[3] || 0)) > 0.3 ? 1 : axis(-(g.axes[3] || 0)) < -0.3 ? -1 : 0;
    if (w && t - gpWheelT >= GP.WHEEL_MS) { gpWheelT = t; now(ptr(p, all, w)); }
    if (!w) gpWheelT = 0;
  }
  window.addEventListener("gamepadconnected", () => gamepadWatch());
  window.addEventListener("gamepaddisconnected", () => gamepadWatch());

  function kvmBind() {
    const c = canvas();
    if (!c || c._kvm) return;
    c._kvm = true;
    for (const t of ["pointermove", "pointerdown", "pointerup", "pointercancel"]) c.addEventListener(t, (e) => pointer(e));
    c.addEventListener("wheel", (e) => pointer(e, e.deltaY < 0 ? 1 : e.deltaY > 0 ? -1 : 0), { passive: false });
    c.addEventListener("contextmenu", (e) => { if (kvm.you) e.preventDefault(); });
    // Leaving pointer lock releases anything still held.
    document.addEventListener("pointerlockchange", () => {
      $("#kvm-lock-hint")?.classList.toggle("hidden", !(kvm.you && kvm.mode === "relative") || locked());
      if (!locked() && btns && kvm.you) { btns = 0; sendMove(gpButtons); }
    });
    window.addEventListener("keydown", keys);
    window.addEventListener("keyup", keys);
    const allUp = () => { held.clear(); sticky.clear(); modsShow(); send({ type: "kvm_keys_up" }); };
    window.addEventListener("blur", () => { if (kvm.you) allUp(); });
    document.addEventListener("visibilitychange", () => { if (document.hidden && kvm.you) allUp(); });
    $("#kvm-take").addEventListener("click", () => send({ type: "kvm_take" }));
    $("#kvm-release").addEventListener("click", () => send({ type: "kvm_release" }));
    $("#kvm-rehome").addEventListener("click", () => send({ type: "kvm_rehome" }));
    // Phones: on-screen keyboards don't give usable key events, so text is typed
    // into a box and sent as key presses; special keys have buttons.
    for (const b of document.querySelectorAll("[data-kvm-key]")) b.addEventListener("click", () => tap(b.dataset.kvmKey));
    // The "show" box is a data-show box (ui.js).
    const sendText = () => {
      const t = $("#kvm-text");
      typeText(t.value);
      t.value = "";
    };
    // Sticky modifiers: tap to hold Ctrl/Alt/Shift/Win down on the source, tap
    // again to let go (phones have no such keys: tap Ctrl, then type c).
    for (const b of document.querySelectorAll("[data-kvm-mod]")) {
      b.addEventListener("click", () => {
        const c = b.dataset.kvmMod, on = !sticky.has(c);
        if (on) sticky.add(c); else sticky.delete(c);
        key(c, on); modsShow();
      });
    }
    // Combinations the browser or the OS would keep for itself (Ctrl+Alt+Del,
    // Alt+Tab, Ctrl+W…): press in order, release in reverse.
    $("#kvm-combo-send").addEventListener("click", () => {
      const codes = $("#kvm-combo").value.split("+");
      for (const c of codes) key(c, true);
      for (const c of [...codes].reverse()) if (!sticky.has(c)) key(c, false);
      modsShow();
    });
    // Type the local clipboard into the source (passwords, commands). Reading
    // the clipboard needs HTTPS and the browser's permission.
    $("#kvm-paste").addEventListener("click", async () => {
      let t;
      try { t = await navigator.clipboard.readText(); }
      catch { $("#kvm-status").textContent = "The browser did not allow reading the clipboard. Paste into the text box instead."; return; }
      if (t.length > PASTE_MAX) { $("#kvm-status").textContent = `Clipboard has ${t.length} characters. Only ${PASTE_MAX} are typed.`; t = t.slice(0, PASTE_MAX); }
      typeText(t);
    });
    $("#kvm-text-send").addEventListener("click", sendText);
    $("#kvm-macro-run").addEventListener("click", () => { const n = $("#kvm-macro").value; if (n) send({ type: "kvm_macro", name: n }); });
    loadMacros();
    $("#kvm-text").addEventListener("keydown", (e) => { if (e.key === "Enter") { e.preventDefault(); sendText(); } });
  }
  // Types text on the source. The server turns it into key presses in the
  // layout the source is set to (Settings → Remote control), so every client
  // types the same way (D73).
  const PASTE_MAX = 4000;
  // Fullscreen, with or without control (D133). While you control the source,
  // Chrome/Edge's Keyboard Lock also hands keys like Ctrl+W, Ctrl+T and Alt+Tab
  // to the page; Esc is left out, so one press leaves (D142).
  //
  // In full screen a bar at the top has Take/Release control, the picture
  // choice, Exit and the stream status. It is always there, above the picture
  // (D142: a bar that hid itself left people without a way out). Leaving full
  // screen gives back control taken there (D142: not control taken in the page).
  function fsSync() {
    const bar = $("#kvm-bar"), can = bar && !bar.classList.contains("hidden");
    $("#fs-take")?.classList.toggle("hidden", !can || kvm.you);
    $("#fs-release")?.classList.toggle("hidden", !can || !kvm.you);
    if ($("#fs-take")) { $("#fs-take").textContent = $("#kvm-take").textContent; $("#fs-take").disabled = $("#kvm-take").disabled; }
    if ($("#fs-scale")) $("#fs-scale").value = scaleMode;
    const st = $("#fs-status"), badges = $("#pv-badges");
    if (st && badges) st.textContent = [...badges.children].map((b) => b.textContent).join(" · ");
  }
  function fsShow() {
    if (!document.fullscreenElement) return;
    fsSync();
    $("#pv-fsbar")?.classList.remove("hidden");
  }
  function setupView() {
    applyScale();
    const setScale = (v) => {
      scaleMode = pictureMode(v);
      localStorage.setItem("tapkvm.pv.scale", scaleMode);
      applyScale(); fsSync();
    };
    const dec = $("#pv-dec");
    if (dec) dec.value = software ? "software" : "auto";
    dec?.addEventListener("change", (e) => {
      software = e.target.value === "software";
      localStorage.setItem("tapkvm.pv.dec", e.target.value);
      if (vcfg) setupVideo(vcfg);
      sendDecoder();
      e.target.blur();
    });
    // Let go of the keyboard after picking, so keys go to the source, not the list.
    $("#pv-scale")?.addEventListener("change", (e) => { setScale(e.target.value); e.target.blur(); });
    $("#fs-scale")?.addEventListener("change", (e) => { setScale(e.target.value); e.target.blur(); });
    $("#fs-take")?.addEventListener("click", () => send({ type: "kvm_take" }));
    $("#fs-release")?.addEventListener("click", () => send({ type: "kvm_release" }));
    $("#fs-exit")?.addEventListener("click", () => document.exitFullscreen?.());
    // The status line follows the badges above the picture.
    const badges = $("#pv-badges");
    if (badges) new MutationObserver(() => { if (document.fullscreenElement) fsSync(); }).observe(badges, { childList: true, subtree: true, characterData: true });
    $("#kvm-fs")?.addEventListener("click", async () => {
      const el = canvas().parentElement;
      try {
        if (document.fullscreenElement) { await document.exitFullscreen(); return; }
        await el.requestFullscreen({ navigationUI: "hide" });
      } catch { /* refused (e.g. iPhone Safari): nothing to undo */ }
    });
    document.addEventListener("fullscreenchange", () => {
      fsKeys.update(Boolean(document.fullscreenElement), kvm.you);
      fsControl.update(Boolean(document.fullscreenElement), kvm.you);
      if (!document.fullscreenElement) {
        $("#pv-fsbar")?.classList.add("hidden");
      } else {
        fsShow(); // and stays: Exit is always in reach
      }
      $("#kvm-fs").textContent = document.fullscreenElement ? "Exit full screen" : "Full screen";
    });
  }
  setupView();
  function typeText(text) { send({ type: "kvm_text", text: text.replace(/\r\n?/g, "\n") }); }
  // Saved macros: names for the list; the server plays them.
  async function loadMacros() {
    const sel = $("#kvm-macro"); if (!sel) return;
    let names = [];
    try { const r = await fetch("/api/kvm/macros", { credentials: "same-origin" }); if (r.ok) names = ((await r.json()).macros || []).map((x) => x.name); } catch { /* list stays empty */ }
    sel.innerHTML = names.map((n) => `<option>${esc(n)}</option>`).join("");
    $("#kvm-macro-row").classList.toggle("hidden", !names.length);
  }
  window.tapkvmLoadMacros = loadMacros;
  function modsShow() {
    for (const b of document.querySelectorAll("[data-kvm-mod]")) {
      const on = sticky.has(b.dataset.kvmMod);
      b.classList.toggle("btn-primary", on);
      b.setAttribute("aria-pressed", String(on));
    }
  }

  function start(token, audio) {
    stop();
    if (typeof VideoDecoder === "undefined") {
      overlay("<div>This browser has no WebCodecs support. Use Chrome, Edge or Safari 16.4+.</div>");
      return;
    }
    wantAudio = audio;
    kvmBind();
    if (audio) { actx = new AudioContext({ sampleRate: 48000, latencyHint: "interactive" }); actx.resume(); }
    overlay(`<div class="spinner"></div><div>Connecting…</div>`);
    ws = new WebSocket(`${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/api/stream`);
    ws._token = token;
    ws.binaryType = "arraybuffer";
    let lastRx = performance.now(), heard = false; // watchdog: a link gone one way says nothing
    ws.onmessage = (ev) => {
      lastRx = performance.now(); heard = true;
      return typeof ev.data === "string" ? onControl(JSON.parse(ev.data)) : onBinary(ev.data);
    };
    const sock = ws;
    ws.onclose = () => { if (ws === sock) teardown(sock._reason || "Connection closed"); };
    $("#pv-start").disabled = true;
    $("#pv-stop").disabled = false;
    $("#pv-snap").disabled = true; // until the first picture is decoded
    gotFrame = false;
    statsTimer = setInterval(() => {
      const now = performance.now(), dt = (now - lastStats) / 1000;
      const quiet = previewSilent(now - lastRx, heard);
      if (quiet) { teardown(quiet); return; }
      const fps = frames / dt;
      $("#pv-stats").textContent = `${fps.toFixed(0)} fps · ${((bytes * 8) / dt / 1e6).toFixed(1)} Mbps`;
      if (ws && ws.readyState === 1) ws.send(JSON.stringify({ type: "client_stats", fps, dropped: 0, buffer_ms: 0 }));
      frames = 0; bytes = 0; lastStats = now;
    }, 1000);
  }

  /** Everything the preview holds goes (P-A4): the socket, statistics,
   *  decoders, sound, and control with its touch bar, keys, pointer lock and
   *  gamepad. `reason` (text) is shown over the picture when given. */
  function teardown(reason) {
    clearInterval(statsTimer); statsTimer = null;
    if (kvm.you) send({ type: "kvm_release" });
    const w = ws; ws = null;
    if (w) { w.onclose = null; w.close(); }
    for (const d of [vdec, adec]) if (d && d.state !== "closed") d.close();
    vdec = adec = null; vcfg = acfg = null; status = null; gate = {}; setups++; audioSt = null;
    if (actx) { actx.close(); actx = null; }
    const idle = previewIdle();
    kvmState(idle.kvm); // hides the control bar and touch keys, cursor back, pointer lock and gamepad off
    kvm = idle.kvm;
    for (const [k, v] of Object.entries(idle.disabled)) { const b = $(`#pv-${k}`); if (b) b.disabled = v; }
    const st = $("#pv-stats"); if (st) st.textContent = "";
    if (reason) overlay(`<div>${esc(reason)}</div>`);
  }
  function stop() {
    teardown(null);
    // The key lock and control taken in full screen end with the stream (D142).
    fsKeys.update(Boolean(document.fullscreenElement), false);
    fsControl.update(Boolean(document.fullscreenElement), false);
  }

  window.tapkvmPreview = { start, stop };
})();
