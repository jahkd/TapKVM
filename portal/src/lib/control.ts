/** Mouse, touch, keyboard and gamepad of this browser, for the HDMI source (D44). */
import { type Ref, type ShallowRef, computed, onBeforeUnmount, onMounted, shallowRef, watch } from 'vue'
import { pictureBox, pointOnPicture, shouldForwardKey, tapkvmKeys } from './pure.js'
import type { KvmState } from './stream'

interface Point { x: number; y: number }
const LONG_PRESS_MS = 600
const SLOP_PX = 10
const MODIFIERS = [['shiftKey', 'Shift'], ['ctrlKey', 'Control'], ['altKey', 'Alt'], ['metaKey', 'Meta']] as const
/** The "standard" layout of the Gamepad API. Another pad still has the stick, A, B and the arrows on most systems. */
const PAD = {
  dead: 0.18, speed: 0.9, slow: 0.25, wheelMs: 140,
  mouse: { 0: 1, 1: 2 } as Record<number, number>,
  keys: { 2: 'Enter', 9: 'Enter', 3: 'Escape', 8: 'Escape', 12: 'ArrowUp', 13: 'ArrowDown', 14: 'ArrowLeft', 15: 'ArrowRight' } as Record<number, string>,
}
const clamp = (n: number, low: number, high: number) => Math.max(low, Math.min(high, n))
/** A stick value with a dead zone, squared for fine control near the centre. */
export function stick(v: number): number {
  const a = Math.abs(v)
  if (a < PAD.dead) return 0
  const s = (a - PAD.dead) / (1 - PAD.dead)
  return Math.sign(v) * s * s
}

interface Touch { id: number; cx: number; cy: number; p: Point; state: 'pending' | 'drag' | 'done'; timer: number }
interface Options {
  canvas: Readonly<ShallowRef<HTMLCanvasElement | null>>
  kvm: Readonly<Ref<KvmState>>
  scale: Readonly<Ref<string>>
  send: (message: Record<string, unknown>) => void
}
export function useControl({ canvas, kvm, scale, send }: Options) {
  const you = computed(() => kvm.value.you)
  const locked = shallowRef(false)
  /** The modifiers that a person holds down with the buttons. */
  const sticky = shallowRef<ReadonlySet<string>>(new Set())
  const pad = shallowRef('')
  /** The keys that the box has as down. */
  const held = new Set<string>()
  let buttons = 0, padButtons = 0
  let last: Point = { x: 0.5, y: 0.5 }

  // ---- Pointer. A place is a part of the picture, so the size on the screen does not matter.
  let pending: Record<string, unknown> | null = null
  let frame = 0
  const at = (p: Point, b: number, wheel = 0) => { last = p; return { type: 'kvm_pointer', x: p.x, y: p.y, buttons: b, wheel } }
  const now = (m: Record<string, unknown>) => { pending = null; send(m) }
  /** Without a button, only the last place of a frame goes out. A drag sends each place, so its shape is complete. */
  function move(m: Record<string, unknown>) {
    if (m.buttons) { now(m); return }
    pending = m
    if (!frame) frame = requestAnimationFrame(() => { frame = 0; if (pending) now(pending) })
  }
  const placeOf = (e: PointerEvent | WheelEvent): Point => { const c = canvas.value!; return pointOnPicture(c.getBoundingClientRect(), c.width, c.height, e.clientX, e.clientY, scale.value) }
  // A capture can fail when the pointer is already gone. It must not stop the gesture.
  const capture = (e: PointerEvent) => { try { canvas.value!.setPointerCapture(e.pointerId) } catch { /* not necessary */ } }

  // Relative mouse: a click captures the pointer, and each movement goes to the source as it is.
  const sum = { dx: 0, dy: 0 }
  let sumFrame = 0
  function sendMove(b: number, wheel = 0) {
    cancelAnimationFrame(sumFrame)
    sumFrame = 0
    const c = canvas.value
    if (!c) return
    const box = pictureBox(c.getBoundingClientRect(), c.width, c.height, scale.value)
    const kx = box.width ? c.width / box.width : 1, ky = box.height ? c.height / box.height : 1
    const dx = Math.round(sum.dx * kx), dy = Math.round(sum.dy * ky)
    sum.dx -= dx / kx; sum.dy -= dy / ky
    send({ type: 'kvm_move', dx: clamp(dx, -32768, 32767), dy: clamp(dy, -32768, 32767), buttons: b, wheel })
  }
  function lockedPointer(e: PointerEvent | WheelEvent, wheel: number) {
    sum.dx += e.movementX || 0; sum.dy += e.movementY || 0
    const b = e.type === 'pointercancel' ? 0 : e.buttons & 31
    if (e.type === 'pointermove' && !wheel && b === buttons) {
      sumFrame ||= requestAnimationFrame(() => sendMove(buttons | padButtons))
      return
    }
    buttons = b
    sendMove(buttons | padButtons, wheel)
  }
  function lock() {
    const c = canvas.value as any
    const plain = () => { Promise.resolve(c.requestPointerLock()).catch(() => {}) }
    try { c.requestPointerLock({ unadjustedMovement: true })?.catch?.(plain) } catch { plain() }
  }

  // Touch: a tap is a click, a touch that moves is a drag, a touch that stays is a right-click.
  let touch: Touch | null = null
  const dropTouch = () => { clearTimeout(touch?.timer); touch = null }
  function touchPointer(e: PointerEvent) {
    const p = placeOf(e)
    if (e.type === 'pointerdown') {
      if (touch) return // a second finger
      capture(e)
      const t: Touch = { id: e.pointerId, cx: e.clientX, cy: e.clientY, p, state: 'pending', timer: 0 }
      touch = t
      now(at(p, 0))
      t.timer = window.setTimeout(() => {
        if (touch !== t || t.state !== 'pending') return
        t.state = 'done'
        now(at(t.p, 2)); now(at(t.p, 0))
        navigator.vibrate?.(30)
      }, LONG_PRESS_MS)
      return
    }
    if (!touch || e.pointerId !== touch.id) return
    if (e.type === 'pointermove') {
      if (touch.state === 'pending' && Math.hypot(e.clientX - touch.cx, e.clientY - touch.cy) > SLOP_PX) {
        clearTimeout(touch.timer)
        touch.state = 'drag'
        now(at(touch.p, 1)) // the press is where the finger went down
      }
      if (touch.state === 'drag') move(at(p, 1))
      return
    }
    if (touch.state === 'pending') { now(at(touch.p, 1)); now(at(touch.p, 0)) } else if (touch.state === 'drag') now(at(p, 0))
    dropTouch()
  }
  function pointer(e: PointerEvent | WheelEvent, wheel = 0) {
    if (!you.value) return
    e.preventDefault()
    if ((e as PointerEvent).pointerType === 'touch') { touchPointer(e as PointerEvent); return }
    if (kvm.value.mode === 'relative') {
      if (locked.value) { lockedPointer(e, wheel); return }
      // This click only captures the mouse. The source does not get it.
      if (e.type === 'pointerdown') { lock(); return }
    }
    if (e.type === 'pointerdown') capture(e as PointerEvent)
    buttons = e.type === 'pointercancel' ? 0 : e.buttons & 31
    const m = at(placeOf(e), buttons | padButtons, wheel)
    if (e.type === 'pointermove') move(m)
    else now(m)
  }
  const wheel = (e: WheelEvent) => pointer(e, -Math.sign(e.deltaY))

  // ---- Keys
  function key(code: string, down: boolean) {
    if (down) held.add(code)
    else held.delete(code)
    send({ type: 'kvm_key', code, down })
  }
  function onKey(e: KeyboardEvent) {
    const code = tapkvmKeys.codeOf(e)
    // A key that was down before a dialog opened still goes up on the source.
    const dialog = !!document.querySelector('dialog[open]') && !held.has(code)
    if (!shouldForwardKey(kvm.value, false, (e.target as Element | null)?.tagName, dialog)) return
    e.preventDefault()
    if (!code || (e.type === 'keydown' && e.repeat)) return
    // A browser can send Shift+A without a press of Shift, so the flags count too.
    if (!MODIFIERS.some(([, m]) => code.startsWith(m))) {
      for (const [flag, m] of MODIFIERS) {
        const ours = [`${m}Left`, `${m}Right`].filter((c) => held.has(c) && !sticky.value.has(c))
        if (e[flag] && !ours.length) key(`${m}Left`, true)
        if (!e[flag]) ours.forEach((c) => key(c, false))
      }
    }
    key(code, e.type === 'keydown')
  }
  const tap = (code: string) => { key(code, true); key(code, false) }
  function toggleModifier(code: string) {
    const next = new Set(sticky.value)
    const on = !next.delete(code)
    if (on) next.add(code)
    sticky.value = next
    key(code, on)
  }
  /** A combination such as "ControlLeft+KeyC": down in order, up in reverse. */
  function combo(keys: string) {
    const codes = keys.split('+')
    codes.forEach((c) => key(c, true))
    codes.reverse().forEach((c) => { if (!sticky.value.has(c)) key(c, false) })
  }
  const forget = () => { held.clear(); sticky.value = new Set() }
  const allUp = () => { if (you.value) { forget(); send({ type: 'kvm_keys_up' }) } }

  // ---- Gamepad. It has no events for the sticks, so a timer reads it while a person controls the source.
  let padTimer = 0, padTime = 0, wheelTime = 0
  let padKeys: Record<string, boolean> = {}
  const pads = () => [...(navigator.getGamepads?.() ?? [])].filter((g): g is Gamepad => !!g?.connected)
  const pressed = (g: Gamepad, i: number) => !!g.buttons[i] && (g.buttons[i].pressed || g.buttons[i].value > 0.5)
  function padStop() {
    clearInterval(padTimer)
    padTimer = 0
    for (const [i, down] of Object.entries(padKeys)) if (down) key(PAD.keys[+i]!, false)
    if (padButtons) { padButtons = 0; now(at(last, buttons)) }
    padKeys = {}
  }
  function padTick() {
    const g = pads()[0]
    if (!you.value || !g) { padStop(); return }
    const t = performance.now(), dt = Math.min(0.1, (t - padTime) / 1000)
    padTime = t
    let b = 0
    for (const [i, bit] of Object.entries(PAD.mouse)) if (pressed(g, +i)) b |= bit
    for (const [i, code] of Object.entries(PAD.keys)) {
      const p = pressed(g, +i)
      if (p !== !!padKeys[i]) key(code, p)
      padKeys[i] = p
    }
    const speed = PAD.speed * (pressed(g, 7) ? PAD.slow : 1) * dt
    const dx = stick(g.axes[0] ?? 0) * speed, dy = stick(g.axes[1] ?? 0) * speed
    const p = { x: clamp(last.x + dx, 0, 1), y: clamp(last.y + dy, 0, 1) }
    // Only a change of a button goes out, so a button that stays down is a drag.
    if (b !== padButtons) { padButtons = b; now(at(p, b | buttons)) } else if (dx || dy) move(at(p, b | buttons))
    const turn = -stick(g.axes[3] ?? 0)
    const w = pressed(g, 4) || turn > 0.3 ? 1 : pressed(g, 5) || turn < -0.3 ? -1 : 0
    if (w && t - wheelTime >= PAD.wheelMs) { wheelTime = t; now(at(p, b | buttons, w)) }
    if (!w) wheelTime = 0
  }
  function padWatch() {
    const all = pads()
    pad.value = all[0]?.id.replace(/\s*\(.*$/, '') ?? ''
    const want = you.value && all.length > 0
    // A timer and not an animation frame: a covered window gets no frames, and a button would stay down.
    if (want && !padTimer) { padTime = performance.now(); padTimer = window.setInterval(padTick, 16) }
    if (!want && padTimer) padStop()
  }

  // On each take, release and take-over, the box lets go of all keys.
  watch(kvm, () => {
    if (!you.value) {
      buttons = 0
      dropTouch()
      if (document.pointerLockElement === canvas.value && canvas.value) document.exitPointerLock()
    }
    padWatch()
    forget()
  }, { flush: 'sync' })

  function lockChange() {
    locked.value = !!canvas.value && document.pointerLockElement === canvas.value
    if (!locked.value && buttons && you.value) { buttons = 0; sendMove(padButtons) }
  }
  /** The back and forward buttons are for the source while a person controls it, and not for the history of this browser. */
  const history = (e: Event) => { if (you.value && (e as MouseEvent).button >= 3 && (locked.value || e.target === canvas.value)) e.preventDefault() }
  const hidden = () => { if (document.hidden) allUp() }
  const listeners: [EventTarget, string, EventListener][] = [
    [window, 'keydown', onKey as EventListener], [window, 'keyup', onKey as EventListener], [window, 'blur', allUp], [document, 'visibilitychange', hidden],
    [document, 'pointerlockchange', lockChange], [window, 'mousedown', history], [window, 'mouseup', history], [window, 'gamepadconnected', padWatch], [window, 'gamepaddisconnected', padWatch],
  ]
  onMounted(() => { listeners.forEach(([t, name, f]) => t.addEventListener(name, f)); padWatch() })
  onBeforeUnmount(() => {
    listeners.forEach(([t, name, f]) => t.removeEventListener(name, f))
    clearInterval(padTimer)
    dropTouch()
    cancelAnimationFrame(frame)
    cancelAnimationFrame(sumFrame)
  })
  return { locked, sticky, pad, pointer, wheel, tap, toggleModifier, combo }
}
