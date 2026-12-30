import { post } from './api'
import { confirmDialog, toast } from './dialogs'

export const PINS_NOTE = 'An administrator must confirm the power pins first (Settings → Remote control → Power)'
/** The state of the source, from its power LED. */
export function powerChip(r: any): [string, string] {
  if (r.pins_paused) return ['pins not confirmed', 'warn']
  if (r.state === 'on') return ['source is on', 'ok']
  if (r.state === 'off') return ['source is off', '']
  return [r.led_line === null ? 'no power LED wired' : 'power LED not read', '']
}
/** Presses a button of the source or wakes it. False: the person said no. */
export async function powerAction(a: { id: string; label: string; disruptive?: boolean }): Promise<boolean> {
  if (a.disruptive && !(await confirmDialog(`${a.label}: the source is cut off without being asked, and unsaved work on it is lost. Continue?`, { title: a.label, action: a.label, danger: true }))) return false
  toast((await post('/api/power/action', { action: a.id })).message || 'Done')
  return true
}
