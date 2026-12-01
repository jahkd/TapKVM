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
  let wantAudio = true, needKey = true, vcfg = null, acfg = null, status = null, nextAudioTime = 0;
  let frames = 0, bytes = 0, lastStats = performance.now(), statsTimer = null;
  let generation = -1;

  const canvas = () => $("#pv-canvas");
  function overlay(html) {
    const o = $("#pv-overlay");
    if (!html) { o.classList.add("hidden"); return; }
    o.innerHTML = html;
    o.classList.remove("hidden");
  }
  function badges() {
    const b = [];
    if (vcfg) b.push(`${vcfg.width}×${vcfg.height}@${vcfg.fps}`, `${(vcfg.bitrate_kbps / 1000).toFixed(1)} Mbps`);
    if (status) {
      if (status.audio !== "active") b.push(status.audio === "unavailable" ? "No audio" : `audio ${status.audio}`);
      b.push(`${status.viewers} viewer${status.viewers === 1 ? "" : "s"}`);
    }
    $("#pv-badges").innerHTML = b.map((x) => `<span>${x.replace(/</g, "&lt;")}</span>`).join("");
  }
  function applyStatus() {
    badges();
    if (!status) return;
    if (status.input === "locked") overlay(null);
    else if (status.input === "unstable") overlay(`<div class="spinner"></div><div>Buffering…</div>`);
    else if (status.input === "starting") overlay(`<div class="spinner"></div><div>Starting stream…</div>`);
    else overlay(`<div class="spinner"></div><div>No HDMI signal — waiting for the source</div>`);
  }

  // Pick the first decoder config the browser supports (hardware if possible).
  async function pickConfig(codec) {
    for (const hw of ["prefer-hardware", "no-preference"]) {
      const c = { codec, optimizeForLatency: true, hardwareAcceleration: hw };
      try { if ((await VideoDecoder.isConfigSupported(c)).supported) return c; } catch { /* try next */ }
    }
    return null;
  }

  let decErrors = [];
  async function setupVideo(cfg) {
    vcfg = cfg;
    if (vdec && vdec.state !== "closed") vdec.close();
    vdec = null;
    const conf = await pickConfig(cfg.codec);
    if (!conf) { overlay(`<div>This browser cannot decode ${cfg.codec.replace(/</g, "&lt;")}</div>`); return; }
    const dec = new VideoDecoder({
      output: (frame) => {
        const c = canvas();
        if (c.width !== frame.displayWidth || c.height !== frame.displayHeight) {
          c.width = frame.displayWidth; c.height = frame.displayHeight;
        }
        c.getContext("2d").drawImage(frame, 0, 0);
        frame.close();
        frames++;
      },
      error: (e) => {
        // Recreate the decoder, but never in a tight loop.
        console.warn("video decoder error", e);
        const now = performance.now();
        decErrors = decErrors.filter((t) => now - t < 10000).concat(now);
        needKey = true;
        if (decErrors.length > 5) { overlay(`<div>Video decoder keeps failing: ${String(e).replace(/</g, "&lt;")}</div>`); return; }
        setTimeout(() => { if (ws && vcfg) setupVideo(vcfg); }, 300 * decErrors.length);
      },
    });
    dec.configure(conf);
    vdec = dec;
    needKey = true;
  }

  function setupAudio(cfg) {
    acfg = cfg;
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
        const now = actx.currentTime;
        // Keep ~80 ms of jitter buffer; resync if we drifted or underran.
        if (nextAudioTime < now + 0.02 || nextAudioTime > now + 0.3) nextAudioTime = now + 0.08;
        const src = actx.createBufferSource();
        src.buffer = buf;
        src.connect(actx.destination);
        src.start(nextAudioTime);
        nextAudioTime += buf.duration;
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
      if (gen !== generation || (flags & 4)) { generation = gen; needKey = true; }
      if (needKey && !key) return;
      needKey = false;
      // Drop frames if the decoder backs up (keep latency low).
      if (vdec.decodeQueueSize > 10 && !key) return;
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
      case "auth_error":
        overlay(`<div>Authentication failed: ${String(m.reason).replace(/</g, "&lt;")}</div>`);
        break;
      case "config":
        if (m.video && (!vcfg || m.video.codec !== vcfg.codec || m.video.width !== vcfg.width || m.video.height !== vcfg.height)) setupVideo(m.video);
        else if (m.video) vcfg = m.video;
        if (m.audio && JSON.stringify(m.audio) !== JSON.stringify(acfg)) setupAudio(m.audio);
        badges();
        break;
      case "status":
        status = m;
        applyStatus();
        break;
      case "ping":
        ws.send(JSON.stringify({ type: "pong", t: m.t }));
        break;
      case "kicked":
        overlay(`<div>Disconnected: ${String(m.reason).replace(/</g, "&lt;")}</div>`);
        break;
    }
  }

  function start(token, audio) {
    stop();
    if (typeof VideoDecoder === "undefined") {
      overlay("<div>This browser has no WebCodecs support. Use Chrome, Edge or Safari 16.4+.</div>");
      return;
    }
    wantAudio = audio;
    if (audio) { actx = new AudioContext({ sampleRate: 48000, latencyHint: "interactive" }); actx.resume(); }
    overlay(`<div class="spinner"></div><div>Connecting…</div>`);
    ws = new WebSocket(`${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/api/stream`);
    ws._token = token;
    ws.binaryType = "arraybuffer";
    ws.onmessage = (ev) => (typeof ev.data === "string" ? onControl(JSON.parse(ev.data)) : onBinary(ev.data));
    ws.onclose = () => { if (ws) overlay("<div>Connection closed</div>"); $("#pv-start").disabled = false; $("#pv-stop").disabled = true; $("#pv-snap").disabled = true; };
    $("#pv-start").disabled = true;
    $("#pv-stop").disabled = false;
    $("#pv-snap").disabled = false;
    statsTimer = setInterval(() => {
      const now = performance.now(), dt = (now - lastStats) / 1000;
      const fps = frames / dt;
      $("#pv-stats").textContent = `${fps.toFixed(0)} fps · ${((bytes * 8) / dt / 1e6).toFixed(1)} Mbps`;
      if (ws && ws.readyState === 1) ws.send(JSON.stringify({ type: "client_stats", fps, dropped: 0, buffer_ms: 0 }));
      frames = 0; bytes = 0; lastStats = now;
    }, 1000);
  }

  function stop() {
    clearInterval(statsTimer);
    const w = ws; ws = null;
    if (w) w.close();
    for (const d of [vdec, adec]) if (d && d.state !== "closed") d.close();
    vdec = adec = null; vcfg = acfg = null; status = null; generation = -1;
    if (actx) { actx.close(); actx = null; }
    const s = $("#pv-start"); if (s) s.disabled = false;
    const t = $("#pv-stop"); if (t) t.disabled = true;
    const n = $("#pv-snap"); if (n) n.disabled = true;
  }

  window.tapkvmPreview = { start, stop };
})();
