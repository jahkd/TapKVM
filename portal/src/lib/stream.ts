/** The picture and the sound of the live preview: the client side of docs/PROTOCOL.md, with WebCodecs. */
import { type ShallowRef, shallowRef } from 'vue'
import { DECODER_SIZES, audioSchedule, clientInfo, decoderConfigs, decoderInfo, frameGate, previewSilent, streamReport } from './pure.js'

const configs = (v: unknown, software: boolean) => decoderConfigs(v, software) as VideoDecoderConfig[]

const HEADER = 16
interface VideoInfo { codec: string; width: number; height: number; fps: number; bitrate_kbps: number }
interface AudioInfo { sample_rate: number; channels: number }
export interface Overlay { text: string; more?: string; busy?: boolean }
export interface KvmState { you: boolean; mode: string; available: boolean; controller: string | null; note?: string }
export const NO_KVM: KvmState = { you: false, mode: 'absolute', available: false, controller: null }

const DECODER_KEY = 'tapkvm.pv.dec'
const SHARE_KEY = 'tapkvm-share-details'
/** HTTPS, or the page that an app opens on its own device and carries in its encrypted connection (D185, D262). */
const encrypted = window.isSecureContext !== false
/** The sound that this person wants. The box can have no sound for a time (D134). */
export const wantAudio = shallowRef(true)

export function useStream(canvas: Readonly<ShallowRef<HTMLCanvasElement | null>>) {
  const running = shallowRef(false)
  const picture = shallowRef(false)
  const overlay = shallowRef<Overlay | null>({ text: 'Press Start preview' })
  /** The words of the box about a picture that is there but flat (D95). */
  const hint = shallowRef('')
  const video = shallowRef<VideoInfo | null>(null)
  const state = shallowRef<any>(null)
  const kvm = shallowRef<KvmState>(NO_KVM)
  const typed = shallowRef('')
  const stats = shallowRef('')
  const software = shallowRef(localStorage.getItem(DECODER_KEY) === 'software')
  const share = shallowRef(localStorage.getItem(SHARE_KEY) === 'yes')
  const decoderNote = shallowRef('')

  let ws: WebSocket | null = null
  let vdec: VideoDecoder | null = null
  let adec: AudioDecoder | null = null
  let actx: AudioContext | null = null
  let audio: AudioInfo | null = null
  let schedule: any = null
  let gate: any = {}
  let reason = ''
  let setups = 0
  let errors: number[] = []
  let answers: any[] = []
  let asked = ''
  let frames = 0, bytes = 0, counted = 0, statsTimer = 0
  // For the report each ten seconds: these only go up while a connection lasts.
  let total = { bytes: 0, received: 0, shown: 0, dropped: 0, errors: 0 }, reportFrom: ReturnType<typeof streamReport>['from'] = null
  let lastPacket = 0, longest = 0

  const send = (o: unknown) => { if (ws?.readyState === 1) ws.send(JSON.stringify(o)) }
  const supported = async (c: VideoDecoderConfig) => { try { return (await VideoDecoder.isConfigSupported(c)).supported === true } catch { return false } }

  /** The first setting that the browser can use: with the graphics chip, if possible. */
  async function pickConfig(v: VideoInfo): Promise<VideoDecoderConfig | null> {
    decoderNote.value = ''
    for (const c of configs(v, software.value)) if (await supported(c)) return c
    if (!software.value) return null
    decoderNote.value = 'This browser has no software decoder for this video. The preview uses Automatic.'
    for (const c of configs(v, false)) if (await supported(c)) return c
    return null
  }
  /** What the browser can play: the box sends more than 1080p at 30 only after this answer. */
  async function askBrowser(v: any) {
    const [hardware, any] = configs(v, false) as [VideoDecoderConfig, VideoDecoderConfig]
    let media: MediaCapabilitiesDecodingInfo | null = null
    try {
      media = await navigator.mediaCapabilities?.decodingInfo({ type: 'file', video: { contentType: `video/mp4; codecs="${v.codec}"`, width: v.width, height: v.height, framerate: v.fps, bitrate: 20_000_000 } }) ?? null
    } catch { /* an old browser: WebCodecs alone decides */ }
    return { hardware: await supported(hardware), any: await supported(any), media }
  }
  async function sendDecoder() {
    const sock = ws
    if (!sock) return
    const all = software.value ? [] : await Promise.all(DECODER_SIZES.map(askBrowser))
    if (ws !== sock) return
    answers = all
    send(decoderInfo(answers, software.value))
    sendClient()
  }
  /** What this browser is, only if the person allows it (D259). An empty message: the box forgets it. */
  function sendClient() {
    if (share.value && encrypted) send(clientInfo(answers, asked, navigator.userAgent, navigator.hardwareConcurrency))
  }
  function setShare(on: boolean) {
    share.value = on
    localStorage.setItem(SHARE_KEY, on ? 'yes' : '')
    if (on) sendClient()
    else send({ type: 'client_info' })
  }

  async function setupVideo(v: VideoInfo) {
    video.value = v
    const mine = ++setups
    if (vdec && vdec.state !== 'closed') vdec.close()
    vdec = null
    const conf = await pickConfig(v)
    if (mine !== setups) return // a newer size or setting came
    if (!conf) { overlay.value = { text: `This browser cannot decode ${v.codec}` }; return }
    const dec = new VideoDecoder({
      output: (frame) => {
        const c = canvas.value
        if (c) {
          if (c.width !== frame.displayWidth || c.height !== frame.displayHeight) { c.width = frame.displayWidth; c.height = frame.displayHeight }
          c.getContext('2d')?.drawImage(frame, 0, 0)
        }
        frame.close()
        frames++
        total.shown++
        picture.value = true
      },
      error: (e) => {
        // A new decoder, but never in a tight loop.
        console.warn('video decoder error', e)
        total.errors++
        const now = performance.now()
        errors = errors.filter((t) => now - t < 10_000).concat(now)
        gate = {}
        if (errors.length > 5) { overlay.value = { text: `Video decoder keeps failing: ${e}` }; return }
        setTimeout(() => { if (ws && video.value) void setupVideo(video.value) }, 300 * errors.length)
      },
    })
    dec.configure(conf)
    vdec = dec
    asked = conf.hardwareAcceleration ?? 'no-preference'
    sendClient()
    gate = {}
  }

  function play(data: AudioData) {
    if (!actx) { data.close(); return }
    const buf = actx.createBuffer(data.numberOfChannels, data.numberOfFrames, data.sampleRate)
    for (let c = 0; c < data.numberOfChannels; c++) {
      const plane = new Float32Array(data.numberOfFrames)
      data.copyTo(plane, { planeIndex: c, format: 'f32-planar' })
      buf.copyToChannel(plane, c)
    }
    data.close()
    // A buffer that adapts, with a fade after a gap (D134).
    const plan = audioSchedule(schedule, actx.currentTime, buf.duration)
    schedule = plan.st
    const src = actx.createBufferSource()
    src.buffer = buf
    if (plan.fade) {
      const g = actx.createGain()
      g.gain.setValueAtTime(0, plan.at)
      g.gain.linearRampToValueAtTime(1, plan.at + Math.min(0.01, buf.duration))
      src.connect(g).connect(actx.destination)
    } else src.connect(actx.destination)
    src.start(plan.at)
  }
  function setupAudio(a: AudioInfo) {
    audio = a
    schedule = null
    if (!wantAudio.value || typeof AudioDecoder === 'undefined') return
    if (adec && adec.state !== 'closed') adec.close()
    actx ??= new AudioContext({ sampleRate: 48_000, latencyHint: 'interactive' })
    adec = new AudioDecoder({ output: play, error: (e) => console.warn('audio decoder error', e) })
    adec.configure({ codec: 'opus', sampleRate: a.sample_rate, numberOfChannels: a.channels })
  }

  function onMedia(buf: ArrayBuffer) {
    if (buf.byteLength < HEADER) return
    const dv = new DataView(buf)
    if (dv.getUint8(0) !== 0x58 || dv.getUint8(1) !== 0x56) return
    const kind = dv.getUint8(3), flags = dv.getUint8(4), gen = dv.getUint16(6)
    const timestamp = Number(dv.getBigUint64(8))
    const data = new Uint8Array(buf, HEADER)
    bytes += buf.byteLength
    total.bytes += buf.byteLength
    if (kind === 1) {
      const now = performance.now()
      if (lastPacket) longest = Math.max(longest, now - lastPacket)
      lastPacket = now
      total.received++
    }
    if (kind === 1 && vdec?.state === 'configured') {
      const key = (flags & 1) !== 0
      gate = frameGate(gate, { key, gen, restart: (flags & 4) !== 0, queue: vdec.decodeQueueSize })
      if (gate.decode) vdec.decode(new EncodedVideoChunk({ type: key ? 'key' : 'delta', timestamp, data }))
      else total.dropped++
    } else if (kind === 2 && adec?.state === 'configured' && state.value?.input === 'locked') {
      adec.decode(new EncodedAudioChunk({ type: 'key', timestamp, data }))
    }
  }

  function onStatus(m: any) {
    state.value = m
    const words = m.hint ? String(m.hint) : ''
    hint.value = m.input === 'locked' ? words : ''
    if (m.input === 'locked') overlay.value = null
    else if (m.input === 'unstable') overlay.value = { text: 'Buffering…', busy: true }
    else if (m.input === 'starting') overlay.value = { text: 'Starting stream…', busy: true }
    else overlay.value = words ? { text: 'No picture', more: words } : { text: 'No HDMI signal: waiting for the source', busy: true }
  }
  const same = (a: VideoInfo | null, b: VideoInfo) => !!a && a.codec === b.codec && a.width === b.width && a.height === b.height
  const ended = (text: string) => { reason = text; overlay.value = { text } }

  function onControl(m: any, token: string) {
    switch (m.type) {
      case 'hello': send({ type: 'auth', token }); break
      case 'auth_ok': void sendDecoder(); break
      case 'auth_error': ended(`Authentication failed: ${m.reason}`); break
      case 'kicked': ended(`Disconnected: ${m.reason}`); break
      case 'config':
        if (m.video) { if (same(video.value, m.video)) video.value = m.video; else void setupVideo(m.video) }
        if (m.audio && JSON.stringify(m.audio) !== JSON.stringify(audio)) setupAudio(m.audio)
        break
      case 'status': onStatus(m); break
      case 'ping': send({ type: 'pong', t: m.t }); break
      case 'kvm_state': typed.value = ''; kvm.value = m; break
      case 'kvm_typed': // the answer to Send text, a paste or a macro (D73)
        typed.value = m.error ? `Not typed: ${m.error}` : m.skipped ? `Typed, except what the source's keyboard layout has no key for: ${[...m.skipped].join(' ')}` : ''
    }
  }

  /** Ends the stream and drops all that it holds. `text` shows over the picture. */
  function stop(text = '') {
    clearInterval(statsTimer)
    if (kvm.value.you) send({ type: 'kvm_release' })
    const sock = ws
    ws = null
    if (sock) { sock.onclose = null; sock.close() }
    for (const d of [vdec, adec]) if (d && d.state !== 'closed') d.close()
    vdec = null; adec = null; audio = null; schedule = null; gate = {}
    setups++
    void actx?.close()
    actx = null
    video.value = null; state.value = null; kvm.value = NO_KVM; typed.value = ''; hint.value = ''; stats.value = ''
    running.value = false; picture.value = false
    if (text) overlay.value = { text }
  }

  function start(token: string) {
    stop()
    if (typeof VideoDecoder === 'undefined') { overlay.value = { text: 'This browser has no WebCodecs support. Use Chrome, Edge or Safari 16.4+.' }; return }
    if (wantAudio.value) { actx = new AudioContext({ sampleRate: 48_000, latencyHint: 'interactive' }); void actx.resume() }
    overlay.value = { text: 'Connecting…', busy: true }
    running.value = true
    reason = ''
    const sock = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/api/stream`)
    ws = sock
    sock.binaryType = 'arraybuffer'
    let lastRx = performance.now(), heard = false
    sock.onmessage = (ev) => {
      lastRx = performance.now(); heard = true
      if (typeof ev.data === 'string') onControl(JSON.parse(ev.data), token)
      else onMedia(ev.data)
    }
    sock.onclose = () => { if (ws === sock) stop(reason || 'Connection closed') }
    counted = performance.now(); frames = 0; bytes = 0
    total = { bytes: 0, received: 0, shown: 0, dropped: 0, errors: 0 }; reportFrom = null; lastPacket = 0; longest = 0
    statsTimer = window.setInterval(() => {
      const now = performance.now(), dt = (now - counted) / 1000
      // A connection that is dead in one direction gives no error.
      const quiet = previewSilent(now - lastRx, heard)
      if (quiet) { stop(quiet); return }
      const fps = frames / dt
      stats.value = `${fps.toFixed(0)} fps · ${((bytes * 8) / dt / 1e6).toFixed(1)} Mbps`
      send({ type: 'client_stats', fps, dropped: 0, buffer_ms: 0 })
      frames = 0; bytes = 0; counted = now
      const c = { ...total, width: video.value?.width, height: video.value?.height }
      const next = streamReport(reportFrom, now, share.value && encrypted, c, Math.max(longest, lastPacket ? now - lastPacket : 0))
      if (next.report) send(next.report)
      if (next.report || !reportFrom) longest = 0
      reportFrom = next.from
    }, 1000)
  }
  function setSoftware(on: boolean) {
    software.value = on
    localStorage.setItem(DECODER_KEY, on ? 'software' : 'auto')
    if (video.value) void setupVideo(video.value)
    void sendDecoder()
  }
  return { running, picture, overlay, hint, video, state, kvm, typed, stats, software, share, decoderNote, send, start, stop, setSoftware, setShare }
}
