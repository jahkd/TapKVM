import { beforeEach, describe, expect, it, vi } from 'vitest'
import { ApiError, api, onElevate, post } from './api'
import { applySession, endSession, session, startSession } from './session'

const reply = (status: number, body: unknown) => new Response(JSON.stringify(body), { status })
const fetchMock = vi.fn<typeof fetch>()

beforeEach(() => {
  fetchMock.mockReset()
  vi.stubGlobal('fetch', fetchMock)
  endSession()
  applySession({ csrf: 'token-1', role: 'admin', user: 'sam', totp_enabled: true, elevated_minutes: 10, elevated_secs: 0 })
  startSession()
})

describe('requests', () => {
  it('send the CSRF token with a change and not with a read', async () => {
    fetchMock.mockImplementation(async () => reply(200, {}))
    await api('/api/status')
    await post('/api/input/rescan')
    const headers = fetchMock.mock.calls.map((c) => (c[1]!.headers as Record<string, string>)['X-CSRF-Token'])
    expect(headers).toEqual([undefined, 'token-1'])
  })

  it('ask for elevation once and then repeat the request', async () => {
    const ask = vi.fn(async () => {})
    onElevate(ask)
    fetchMock.mockResolvedValueOnce(reply(403, { error: 'locked', code: 'elevation_required' })).mockResolvedValueOnce(reply(200, { ok: 1 }))
    expect(await post('/api/system/reboot')).toEqual({ ok: 1 })
    expect(ask).toHaveBeenCalledTimes(1)
  })

  it('do not ask twice when the box still refuses', async () => {
    const ask = vi.fn(async () => {})
    onElevate(ask)
    fetchMock.mockImplementation(async () => reply(403, { error: 'locked', code: 'elevation_required' }))
    await expect(post('/api/system/reboot')).rejects.toBeInstanceOf(ApiError)
    expect(ask).toHaveBeenCalledTimes(1)
  })
})

describe('the end of a session', () => {
  it('shows the sign-in when the box knows no session', async () => {
    fetchMock.mockResolvedValue(reply(401, { error: 'login required' }))
    await expect(api('/api/status')).rejects.toThrow()
    expect(session.signedIn).toBe(false)
  })

  it('keeps the page for a wrong password in an open session', async () => {
    fetchMock.mockResolvedValue(reply(401, { error: 'wrong password', code: 'wrong_password' }))
    await expect(post('/api/elevate', { password: 'x' })).rejects.toThrow('wrong password')
    expect(session.signedIn).toBe(true)
  })

  it('is not caused by a late answer to an earlier session', async () => {
    let answer!: (r: Response) => void
    fetchMock.mockReturnValueOnce(new Promise((r) => { answer = r }))
    const late = api('/api/status')
    endSession()
    startSession()
    answer(reply(401, { error: 'login required' }))
    await expect(late).rejects.toThrow()
    expect(session.signedIn).toBe(true)
  })
})
