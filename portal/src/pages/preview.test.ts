import { type VueWrapper, flushPromises } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { fakeBox, openPage } from '@/test/box'
import Preview from './preview.vue'

class FakeSocket {
  static last: FakeSocket
  static count = 0
  readyState = 1
  sent: any[] = []
  onmessage: ((e: { data: unknown }) => void) | null = null
  onclose: (() => void) | null = null
  constructor(public url: string) { FakeSocket.last = this; FakeSocket.count++ }
  send(t: string) { this.sent.push(JSON.parse(t)) }
  close() { this.readyState = 3; this.onclose?.() }
  tell(m: unknown) { this.onmessage?.({ data: JSON.stringify(m) }) }
}
const decoded: string[] = []
let decoderErrors: ((e: Error) => void)[] = []
class FakeDecoder {
  static isConfigSupported = async () => ({ supported: true })
  state = 'unconfigured'
  decodeQueueSize = 0
  constructor(private o: { output: (f: unknown) => void; error: (e: Error) => void }) { decoderErrors.push(o.error) }
  configure() { this.state = 'configured' }
  decode(c: { type: string }) { decoded.push(c.type); this.o.output({ displayWidth: 640, displayHeight: 360, close() {} }) }
  close() { this.state = 'closed' }
}
function packet(flags: number, gen = 1) {
  const v = new DataView(new ArrayBuffer(20))
  v.setUint8(0, 0x58); v.setUint8(1, 0x56); v.setUint8(3, 1); v.setUint8(4, flags); v.setUint16(6, gen)
  return v.buffer
}
const POWER = { state: 'on', actions: [{ id: 'wake', label: 'Wake', available: true }] }
const video = { codec: 'avc1.640028', width: 1920, height: 1080, fps: 30, bitrate_kbps: 4000 }
const mine = { type: 'kvm_state', you: true, mode: 'absolute', available: true, controller: 'ann' }
let box: ReturnType<typeof fakeBox>
let w: VueWrapper
beforeEach(() => {
  decoded.length = 0; decoderErrors = []; FakeSocket.count = 0
  localStorage.clear()
  vi.stubGlobal('WebSocket', FakeSocket)
  vi.stubGlobal('VideoDecoder', FakeDecoder)
  vi.stubGlobal('EncodedVideoChunk', class { type: string; constructor(o: { type: string }) { this.type = o.type } })
  vi.stubGlobal('AudioContext', class { currentTime = 0; resume = async () => {}; close = async () => {} })
  vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockReturnValue({ drawImage() {} } as any)
  vi.spyOn(HTMLCanvasElement.prototype, 'getBoundingClientRect').mockReturnValue({ left: 0, top: 0, width: 640, height: 360, right: 640, bottom: 360, x: 0, y: 0 } as DOMRect)
  HTMLCanvasElement.prototype.setPointerCapture = vi.fn()
  box = fakeBox({ 'POST /api/session/stream-token': { token: 'T' }, 'GET /api/kvm/macros': { macros: [{ name: 'login' }] }, 'GET /api/power': POWER }, ['dashboard.view', 'kvm.control', 'power.control'])
})
afterEach(() => w?.unmount())
async function playing() {
  w = await openPage(Preview)
  await w.get('#pv-start').trigger('click')
  await flushPromises()
  const s = FakeSocket.last
  s.tell({ type: 'hello' }); s.tell({ type: 'auth_ok' }); s.tell({ type: 'config', video }); s.tell({ type: 'status', input: 'locked', audio: 'active', viewers: 2 })
  await flushPromises()
  return s
}
const keys = (s: FakeSocket) => s.sent.filter((m) => m.type === 'kvm_key').map((m) => `${m.code}${m.down ? '+' : '-'}`)
const press = (type: string, code: string, more = {}) => window.dispatchEvent(new KeyboardEvent(type, { code, key: code, cancelable: true, ...more }))

describe('the picture', () => {
  it('signs the stream in, shows the picture and waits for a key frame', async () => {
    const s = await playing()
    expect(s.sent[0]).toEqual({ type: 'auth', token: 'T' })
    s.onmessage?.({ data: packet(0) })
    expect(decoded).toEqual([])
    expect(w.get('#pv-snap').attributes('disabled'), 'no picture yet').toBeDefined()
    s.onmessage?.({ data: packet(1) })
    s.onmessage?.({ data: packet(0) })
    await flushPromises()
    expect(decoded).toEqual(['key', 'delta'])
    expect(w.get('#pv-snap').attributes('disabled')).toBeUndefined()
    expect(w.get('#pv-badges').text()).toContain('2 viewers')
  })
  it('tells the box about this browser only after a consent (D259)', async () => {
    const s = await playing()
    const told = () => s.sent.filter((m) => m.type === 'client_info')
    expect(told()).toEqual([])
    await w.get('#pv-share').setValue(true)
    expect(told()).toHaveLength(1)
    expect(told()[0].system).toContain(navigator.userAgent)
    expect(told()[0].playing).toBe('WebCodecs: the page asked for the video hardware')
    await w.get('#pv-share').setValue(false)
    expect(told()[1]).toEqual({ type: 'client_info' }) // the box forgets it
    expect(localStorage.getItem('tapkvm-share-details')).toBe('')
  })
  it('sends a report after six seconds and then each ten, only if the person allows it', async () => {
    vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval', 'performance'] })
    try {
      const s = await playing()
      const reports = () => s.sent.filter((m) => m.type === 'stream_report')
      const play = (seconds: number) => { for (let i = 0; i < seconds * 2; i++) { s.onmessage?.({ data: packet(1) }); vi.advanceTimersByTime(500) } }
      play(15)
      expect(reports()).toEqual([])
      await w.get('#pv-share').setValue(true)
      play(7)
      expect(reports()).toHaveLength(1)
      expect(reports()[0]).toMatchObject({ seconds: 6, received: 12, shown: 12, dropped: 0, errors: 0, width: 1920, height: 1080, longest_gap_ms: 500 })
      expect(reports()[0].kbps).toBe(0) // 20 bytes twice a second
      play(9)
      expect(reports()).toHaveLength(1)
      play(1)
      expect(reports()[1]).toMatchObject({ seconds: 10, received: 20 })
      await w.get('#pv-share').setValue(false)
      play(21)
      expect(reports()).toHaveLength(2)
    } finally { vi.useRealTimers() }
  })
  it('ignores a packet that is not from TapKVM', async () => {
    const s = await playing()
    s.onmessage?.({ data: new ArrayBuffer(4) })
    s.onmessage?.({ data: new ArrayBuffer(40) })
    expect(decoded).toEqual([])
  })
  it('does not start when the person left before the token came', async () => {
    let answer!: (r: Response) => void
    box.answers['POST /api/session/stream-token'] = () => new Promise<Response>((r) => { answer = r })
    vi.stubGlobal('fetch', vi.fn<typeof fetch>(async (url) => (String(url).includes('stream-token') ? new Promise<Response>((r) => { answer = r }) : new Response('{}'))))
    w = await openPage(Preview)
    await w.get('#pv-start').trigger('click')
    w.unmount()
    answer(new Response('{"token":"T"}'))
    await flushPromises()
    expect(FakeSocket.count).toBe(0)
  })
  it('gives control back and closes the stream when the person leaves', async () => {
    const s = await playing()
    s.tell(mine)
    w.unmount()
    expect(s.sent.at(-1)).toEqual({ type: 'kvm_release' })
    expect(s.readyState).toBe(3)
  })
  it('keeps the reason of the box on the screen', async () => {
    const s = await playing()
    s.tell({ type: 'kicked', reason: 'an administrator' })
    s.close()
    await flushPromises()
    expect(w.get('#pv-overlay').text()).toBe('Disconnected: an administrator')
    expect(w.get('#pv-start').attributes('disabled')).toBeUndefined()
  })
  it('stops after many decoder errors', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout'] })
    vi.spyOn(console, 'warn').mockImplementation(() => {})
    try {
      await playing()
      for (let i = 0; i < 6; i++) { decoderErrors.at(-1)!(new Error('bad')); await vi.advanceTimersByTimeAsync(3000) }
      const n = decoderErrors.length
      await vi.advanceTimersByTimeAsync(60_000)
      expect(decoderErrors).toHaveLength(n)
      expect(w.get('#pv-overlay').text()).toContain('keeps failing')
    } finally { vi.useRealTimers() }
  })
  it('remembers software decoding in this browser and tells the box', async () => {
    const s = await playing()
    s.sent.length = 0
    await w.get('#pv-dec').setValue('software')
    await flushPromises()
    expect(localStorage.getItem('tapkvm.pv.dec')).toBe('software')
    expect(s.sent.length).toBeGreaterThan(0)
  })
})

describe('control', () => {
  it('sends keys only while the person controls the source', async () => {
    const s = await playing()
    press('keydown', 'KeyA')
    expect(keys(s)).toEqual([])
    s.tell(mine)
    press('keydown', 'KeyA'); press('keyup', 'KeyA')
    expect(keys(s)).toEqual(['KeyA+', 'KeyA-'])
  })
  it('lets all keys go when the window loses the focus', async () => {
    const s = await playing()
    s.tell(mine)
    press('keydown', 'KeyA')
    window.dispatchEvent(new Event('blur'))
    expect(s.sent.at(-1)).toEqual({ type: 'kvm_keys_up' })
  })
  it('sends the pointer as a part of the picture', async () => {
    const s = await playing()
    s.tell(mine)
    await flushPromises()
    await w.get('#pv-canvas').trigger('pointerdown', { clientX: 320, clientY: 90, buttons: 1, pointerType: 'mouse' })
    expect(s.sent.at(-1)).toMatchObject({ type: 'kvm_pointer', x: 0.5, y: 0.25, buttons: 1 })
  })
  it('sends the back and forward buttons to the source, and not to the history of the browser', async () => {
    const s = await playing()
    const canvas = w.get('canvas').element
    const down = () => { const e = new MouseEvent('mousedown', { button: 3, buttons: 8, bubbles: true, cancelable: true }); canvas.dispatchEvent(e); return e.defaultPrevented }
    expect(down(), 'only while the person has control').toBe(false)
    s.tell(mine)
    await flushPromises()
    expect(down()).toBe(true)
    for (const buttons of [8, 16, 31]) {
      canvas.dispatchEvent(new PointerEvent('pointerdown', { clientX: 320, clientY: 90, buttons, bubbles: true, cancelable: true }))
      expect(s.sent.at(-1)).toMatchObject({ type: 'kvm_pointer', buttons })
    }
  })
  it('turns a tap into a click, and a touch that moves into a drag from its start', async () => {
    const s = await playing()
    s.tell(mine)
    await flushPromises()
    const c = w.get('#pv-canvas')
    const at = (clientX: number, clientY: number) => ({ clientX, clientY, pointerId: 1, pointerType: 'touch' })
    const pointers = () => s.sent.filter((m) => m.type === 'kvm_pointer').map((m) => [m.x, m.buttons])
    await c.trigger('pointerdown', at(64, 36)); await c.trigger('pointerup', at(64, 36))
    expect(pointers()).toEqual([[0.1, 0], [0.1, 1], [0.1, 0]])
    s.sent.length = 0
    await c.trigger('pointerdown', at(64, 36)); await c.trigger('pointermove', at(320, 36)); await c.trigger('pointerup', at(320, 36))
    expect(pointers()).toEqual([[0.1, 0], [0.1, 1], [0.5, 1], [0.5, 0]])
  })
  it('sends a combination down in order and up in reverse, and keeps a held modifier', async () => {
    const s = await playing()
    s.tell(mine)
    await flushPromises()
    await w.get('#kvm-combo-send').trigger('click')
    expect(keys(s)).toEqual(['ControlLeft+', 'AltLeft+', 'Delete+', 'Delete-', 'AltLeft-', 'ControlLeft-'])
    s.sent.length = 0
    const ctrl = w.findAll('#kvm-touch button').find((b) => b.text() === 'Ctrl')!
    await ctrl.trigger('click')
    expect(ctrl.attributes('aria-pressed')).toBe('true')
    await w.get('#kvm-combo').setValue('ControlLeft+KeyC')
    await w.get('#kvm-combo-send').trigger('click')
    expect(keys(s).at(-1)).toBe('KeyC-')
  })
  it('types text, runs a macro and shows what the box could not type', async () => {
    const s = await playing()
    s.tell(mine)
    await flushPromises()
    await w.get('#kvm-text').setValue('secret')
    await w.get('#kvm-text').trigger('keydown.enter')
    expect(s.sent.at(-1)).toEqual({ type: 'kvm_text', text: 'secret' })
    expect((w.get('#kvm-text').element as HTMLInputElement).value).toBe('')
    await w.get('#kvm-macro-run').trigger('click')
    expect(s.sent.at(-1)).toEqual({ type: 'kvm_macro', name: 'login' })
    s.tell({ type: 'kvm_typed', skipped: 'ñ' })
    await flushPromises()
    expect(w.get('#kvm-status').text()).toContain('no key for: ñ')
  })
  it('offers to take over from another person', async () => {
    const s = await playing()
    s.tell({ ...mine, you: false, controller: 'bob' })
    await flushPromises()
    expect(w.get('#kvm-take').text()).toBe('Take over from bob')
    expect(w.find('#kvm-touch').exists()).toBe(false)
  })
})
