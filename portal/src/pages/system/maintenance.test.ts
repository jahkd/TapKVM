import { type VueWrapper, flushPromises } from '@vue/test-utils'
import { afterEach, expect, it } from 'vitest'
import { session } from '@/lib/session'
import { status } from '@/lib/status'
import { answerConfirm, fakeBox, openPage } from '@/test/box'
import Maintenance from './maintenance.vue'

const update = (last: unknown, more = {}) => ({ running_version: '1.6.1', channel: 'deb', keys: ['k'], installs: [], log: [], github: { repo: 'a/b', setting: '', built_in: 'a/b', auto: true, last }, ...more })
const newer = { latest: '1.6.2', newer: true, installable: true, checked: 5, package: { name: 'x.tapkvmpkg', size: 5e6 } }
const start = async (u: unknown, more = {}) => {
  const b = fakeBox({ 'GET /api/update': u, 'GET /api/client/builds': {}, ...more }, ['settings.view', 'system.manage', 'security.manage'])
  session.elevatedUntil = Date.now() + 600_000
  return b
}
let w: VueWrapper
const names = () => w.findAll('button').map((b) => b.text())
afterEach(() => { w.unmount(); session.elevatedUntil = 0; status.value = undefined as never })

it('offers the update, and after it only the same version again', async () => {
  const b = await start(update(newer))
  w = await openPage(Maintenance)
  expect(names()).toContain('Download and install')
  expect(names()).not.toContain('Reinstall this version')
  w.unmount()
  b.answers['GET /api/update'] = update({ ...newer, latest: '1.6.1', newer: false, installable: false, reinstallable: true })
  w = await openPage(Maintenance)
  expect(names()).not.toContain('Download and install')
  expect(names()).toContain('Reinstall this version')
})

it('locks the update source until the box says what it is', async () => {
  const b = await start(() => new Response('{"error":"busy"}', { status: 503 }))
  w = await openPage(Maintenance)
  const locked = () => ['repo', 'auto', 'save'].map((x) => w.get(`#upd-gh-${x}`).attributes('disabled') !== undefined)
  expect(locked()).toEqual([true, true, true])
  w.unmount()
  b.answers['GET /api/update'] = update(newer)
  w = await openPage(Maintenance)
  expect(locked()).toEqual([false, false, false])
  expect(w.get<HTMLInputElement>('#upd-gh-auto').element.checked).toBe(true)
})

it('installs from GitHub only after a yes', async () => {
  const b = await start(update(newer), { 'POST /api/update/github': { release: '1.6.2' } })
  w = await openPage(Maintenance)
  const sent = () => b.sent.filter((s) => s.what === 'POST /api/update/github')
  await w.get('#upd-gh-go').trigger('click')
  await answerConfirm(false)
  expect(sent()).toEqual([])
  await w.get('#upd-gh-go').trigger('click')
  await answerConfirm(true)
  await flushPromises()
  expect(sent()).toHaveLength(1)
})

it('removes the own certificate only after a yes', async () => {
  const b = await start(update(null), { 'POST /api/system/tls/self-signed': { fingerprint: 'AB' } })
  status.value = { server: { custom_tls: true } }
  w = await openPage(Maintenance)
  await w.get('#tls-revert').trigger('click')
  await answerConfirm(false)
  expect(b.sent.map((s) => s.what)).not.toContain('POST /api/system/tls/self-signed')
})
