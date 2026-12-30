import { signedOut } from './pure.js'
import { endSession, session } from './session'

export interface ApiOptions {
  method?: string
  body?: unknown
  headers?: Record<string, string>
  signal?: AbortSignal
}
interface ErrorBody { error?: string; code?: string; risk?: string; reason?: string }

export class ApiError extends Error {
  status: number
  code?: string
  /** An accepted-risk question (D142): which risk, and why. */
  risk?: string
  reason?: string
  constructor(message: string, status: number, data?: ErrorBody | null) {
    super(message)
    this.status = status
    this.code = data?.code
    this.risk = data?.risk
    this.reason = data?.reason
  }
}

/** Polls the page makes on its own do not count as activity: an open tab still signs out. */
export const BACKGROUND: ApiOptions = { headers: { 'X-TapKVM-Background': '1' } }

let elevate: () => Promise<void> = async () => { throw new Error('cancelled') }
export function onElevate(ask: () => Promise<void>) { elevate = ask }

function sessionEnded(era: number) {
  if (session.signedIn && era === session.era) endSession()
}

export async function rawApi<T = any>(path: string, opts: ApiOptions = {}): Promise<T> {
  const era = session.era
  const method = opts.method ?? (opts.body !== undefined ? 'POST' : 'GET')
  const headers: Record<string, string> = {}
  if (method !== 'GET') headers['X-CSRF-Token'] = session.csrf
  Object.assign(headers, opts.headers)
  if (opts.body !== undefined) headers['Content-Type'] = 'application/json'
  const r = await fetch(path, {
    method,
    headers,
    credentials: 'same-origin',
    signal: opts.signal,
    body: opts.body === undefined ? undefined : JSON.stringify(opts.body),
  })
  session.answeredAt = Date.now()
  const data = await r.json().catch(() => null)
  if (signedOut({ status: r.status, code: data?.code }) && method === 'GET' && path !== '/api/session') sessionEnded(era)
  if (!r.ok) throw new ApiError(data?.error || `${r.status} ${r.statusText}`, r.status, data)
  return data as T
}

export async function api<T = any>(path: string, opts: ApiOptions = {}, repeated = false): Promise<T> {
  const era = session.era
  try {
    return await rawApi<T>(path, opts)
  } catch (e) {
    if (!(e instanceof ApiError)) throw e
    if (signedOut(e) && path !== '/api/login') {
      sessionEnded(era)
      throw new ApiError('login required', 401)
    }
    if (e.code !== 'elevation_required' || repeated) throw e
    await elevate()
    return api<T>(path, opts, true)
  }
}

export const post = <T = any>(path: string, body: unknown = {}) => api<T>(path, { method: 'POST', body })
