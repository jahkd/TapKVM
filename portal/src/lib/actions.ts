import ElevateDialog from '@/components/ElevateDialog.vue'
import { api, onElevate, post } from './api'
import { openDialog } from './ask'
import { confirmDialog } from './dialogs'
import { withRisk as pureWithRisk } from './pure.js'
import { session } from './session'

/** Asks for the code of the authenticator, or for the password without one (D30). */
export async function elevate(): Promise<void> {
  if (!session.elevatedMinutes) session.elevatedMinutes = (await api('/api/session')).elevated_minutes
  const answer = await openDialog(ElevateDialog, { minutes: session.elevatedMinutes })
  const r = await post('/api/elevate', answer)
  session.elevatedUntil = Date.now() + r.elevated_secs * 1000
}
onElevate(elevate)

/** A plain download cannot ask for the code, so ask first. */
export async function ensureElevated(): Promise<void> {
  if (session.elevatedUntil - Date.now() <= 15_000) await elevate()
}

export const RISK = { ask: confirmDialog, request: api }
/** Sends a request that can ask to accept a risk first (D142). */
export const withRisk = (path: string, body: unknown): Promise<any> => pureWithRisk(path, body, RISK)

export function download(url: string) {
  const a = Object.assign(document.createElement('a'), { href: url, download: '' })
  document.body.append(a)
  a.click()
  a.remove()
}
