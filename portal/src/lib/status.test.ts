import { beforeEach, expect, it, vi } from 'vitest'
import { endSession, session, startSession } from './session'
import { offline, page, refreshStatus, status } from './status'

const fetchMock = vi.fn<typeof fetch>()
const body = (version = '1.6.2', extra = {}) => ({ server: { name: 'box', version }, me: { perms: ['dashboard.view'], elevated_secs: 0 }, ...extra })
const reply = (b: unknown) => new Response(JSON.stringify(b))
beforeEach(() => {
  endSession(); startSession()
  status.value = null
  page.reload = vi.fn()
  fetchMock.mockReset()
  vi.stubGlobal('fetch', fetchMock)
})

it('takes the permissions from the status', async () => {
  fetchMock.mockResolvedValue(reply(body()))
  await refreshStatus()
  expect(session.perms).toEqual(['dashboard.view'])
  expect(status.value.server.name).toBe('box')
})

it('drops an answer that is older than the one shown', async () => {
  let first!: (r: Response) => void
  fetchMock.mockReturnValueOnce(new Promise((r) => { first = r })).mockResolvedValueOnce(reply(body('1.6.2', { mark: 'new' })))
  const old = refreshStatus()
  await refreshStatus()
  first(reply(body('1.6.2', { mark: 'old' })))
  await old
  expect(status.value.mark).toBe('new')
})

it('does not poll while an answer is still out', async () => {
  fetchMock.mockReturnValue(new Promise(() => {}))
  void refreshStatus()
  await refreshStatus(true)
  expect(fetchMock).toHaveBeenCalledTimes(1)
})

it('loads the page again after an update of the box', async () => {
  fetchMock.mockResolvedValueOnce(reply(body('1.6.2'))).mockResolvedValueOnce(reply(body('1.6.3')))
  await refreshStatus()
  expect(page.reload).not.toHaveBeenCalled()
  await refreshStatus()
  expect(page.reload).toHaveBeenCalledTimes(1)
})

it('says that the box is silent only after ten seconds', async () => {
  fetchMock.mockRejectedValue(new TypeError('network'))
  session.answeredAt = Date.now() - 11_000
  await refreshStatus()
  expect(offline(Date.now())).toBe(true)
  expect(offline(Date.now() - 5_000)).toBe(false)
})
