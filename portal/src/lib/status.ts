import { shallowRef } from 'vue'
import { ApiError, BACKGROUND, api } from './api'
import { acceptReply, boxSilent, versionChanged } from './pure.js'
import { session } from './session'

/** The last status of the box. Each page reads it; one poll fetches it. */
export const status = shallowRef<any>(null)
/** Moves with the poll, for texts that count time. */
export const clock = shallowRef(Date.now())
/** The number of the last request: an answer to an older one is out of date. */
export const poll = { asked: 0, shown: 0, inFlight: 0 }
export const page = { reload: () => location.reload() }

const failed = shallowRef(false)
let pageVersion: string | undefined
let timer = 0

export const offline = (now: number): boolean => boxSilent(failed.value, session.answeredAt, now)

/** `fromTimer`: the poll waits while an answer is out. A page change or an action asks at once. */
export async function refreshStatus(fromTimer = false): Promise<void> {
  if (!session.signedIn || document.hidden || (fromTimer && poll.inFlight)) return
  const seq = ++poll.asked
  const era = session.era
  poll.inFlight++
  let s: any
  try {
    // One request on a dead connection must not stop the poll.
    s = await api('/api/status', { ...BACKGROUND, signal: AbortSignal.timeout?.(15_000) })
    failed.value = false
  } catch (e) {
    failed.value = !(e instanceof ApiError)
    return
  } finally {
    poll.inFlight--
  }
  if (era !== session.era || !acceptReply(poll.shown, seq)) return
  poll.shown = seq
  // After an update, this page is the page of the old version.
  if (versionChanged(pageVersion, s.server.version)) { page.reload(); return }
  pageVersion ||= s.server.version
  if (s.me) session.elevatedUntil = s.me.elevated_secs ? Date.now() + s.me.elevated_secs * 1000 : 0
  const perms: string[] = s.me?.perms ?? []
  if (perms.join() !== session.perms.join()) session.perms = perms
  status.value = s
}

const tick = () => { clock.value = Date.now(); void refreshStatus(true) }
const seen = () => {
  // The silence of a hidden tab is not the silence of the box.
  session.answeredAt = Date.now()
  void refreshStatus()
}

export function startStatus() {
  stopStatus()
  timer = window.setInterval(tick, 2000)
  document.addEventListener('visibilitychange', seen)
  void refreshStatus()
}
export function stopStatus() {
  clearInterval(timer)
  document.removeEventListener('visibilitychange', seen)
  failed.value = false
  status.value = null
}
