import { reactive } from 'vue'
import { permAllows } from './pure.js'

export interface SessionAnswer {
  csrf: string
  role: string
  user: string
  totp_enabled?: boolean
  elevated_minutes?: number
  elevated_secs?: number
}

/** The signed-in account. The server enforces each action: this only shows what it allows. */
export const session = reactive({
  csrf: '',
  role: '',
  user: '',
  totp: false,
  signedIn: false,
  /** A new number at each sign-in and sign-out, so a late answer never touches the next session. */
  era: 0,
  elevatedUntil: 0,
  elevatedMinutes: 0,
  perms: [] as string[],
  /** The box answered last at this time, with any status code. */
  answeredAt: 0,
})

export function applySession(s: SessionAnswer) {
  session.csrf = s.csrf
  session.role = s.role
  session.user = s.user
  session.totp = !!s.totp_enabled
  session.elevatedMinutes = s.elevated_minutes || 0
  session.elevatedUntil = s.elevated_secs ? Date.now() + s.elevated_secs * 1000 : 0
}

export function startSession() {
  session.signedIn = true
  session.era++
}

export function endSession() {
  Object.assign(session, { signedIn: false, csrf: '', perms: [], elevatedUntil: 0 })
  session.era++
}

export const can = (perm: string): boolean => permAllows(session.perms, perm)
