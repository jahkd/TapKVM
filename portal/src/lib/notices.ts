import { shallowRef } from 'vue'
import { BACKGROUND, api } from './api'
import { taskButton } from './pure.js'
import { session } from './session'

/** The bell (D161): long actions and alerts that this account may see, newest first. */
export const notices = shallowRef<any[]>([])
export const unread = shallowRef(0)
export const bellOpen = shallowRef(false)
let timer = 0
let followed = 0

export async function loadNotices(): Promise<void> {
  const era = session.era
  let r: any
  try { r = await api('/api/notices', BACKGROUND) } catch { return }
  if (era !== session.era) return // signed out meanwhile: not for the next account
  notices.value = r.items ?? []
  unread.value = Number(r.unread) || 0
}
/** Every 15 s, and every 2 s while the list is open or a task of this account runs. */
export function scheduleNotices() {
  clearTimeout(timer)
  if (!session.signedIn) return
  const fast = bellOpen.value || followed > 0 || notices.value.some((n) => n.state === 'running' && n.actor === session.user)
  timer = window.setTimeout(async () => { await loadNotices(); scheduleNotices() }, fast ? 2000 : 15_000)
}
export function stopNotices() {
  clearTimeout(timer)
  notices.value = []
  unread.value = 0
  bellOpen.value = false
}

/** Waits for the end of task `id` and returns it. `step` gets the text for a button. A sign-out cancels. */
export async function followTask(id: number, label = '', step: (text: string) => void = () => {}): Promise<any> {
  const era = session.era
  followed++
  scheduleNotices()
  try {
    for (;;) {
      await new Promise((r) => setTimeout(r, 1500))
      if (era !== session.era) throw new Error('cancelled')
      await loadNotices()
      const n = notices.value.find((x) => x.id === id)
      if (!n) continue
      if (n.state !== 'running') return n
      step(taskButton(n, label))
    }
  } finally {
    followed--
  }
}
