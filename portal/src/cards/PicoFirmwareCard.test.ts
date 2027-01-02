import { type VueWrapper, flushPromises } from '@vue/test-utils'
import { afterEach, expect, it } from 'vitest'
import { picoOffer } from '@/lib/pure.js'
import { session } from '@/lib/session'
import { status } from '@/lib/status'
import { answerConfirm, fakeBox, openPage } from '@/test/box'
import Maintenance from '@/pages/system/maintenance.vue'

const file = (v: string, b: string) => ({ name: `tapkvm-hid-bridge-${v}-${b}.uf2`, url: `https://github.com/a/b/releases/download/server-v${v}/tapkvm-hid-bridge-${v}-${b}.uf2` })
const found = (v: string) => ({ latest: v, newer: false, checked: 5, package: null, firmware: { pico: file(v, 'pico'), pico2: file(v, 'pico2') } })
const update = (last: unknown) => ({ running_version: '1.8.0', channel: 'deb', keys: ['k'], installs: [], log: [], github: { repo: 'a/b', setting: '', built_in: 'a/b', auto: true, last } })
const kvm = (version: string | null, more = {}) => ({ enabled: true, adapter: 'bridge', serial_port: '/dev/serial0', firmware: { packaged: '1.8.0', busy: false, percent: null, asked: true, pico: { board: 'Pico', version, packaged: '1.8.0', current: false, note: '' } }, ...more })
const ALL = ['settings.view', 'system.manage', 'security.manage']
let w: VueWrapper
async function open(last: unknown, k: unknown, perms = ALL, more = {}) {
  const b = fakeBox({ 'GET /api/update': update(last), 'GET /api/client/builds': {}, 'GET /api/kvm': k, 'POST /api/kvm/firmware': { note: 'The Pico now runs firmware 1.8.1.' }, ...more }, perms)
  session.elevatedUntil = Date.now() + 600_000
  w = await openPage(Maintenance)
  return b
}
const jobs = (b: { sent: any[] }) => b.sent.filter((s) => s.what === 'POST /api/kvm/firmware')
afterEach(() => { w?.unmount(); session.elevatedUntil = 0; status.value = undefined as never })

it('offers a newer version, the same one again, and never an older one', () => {
  const on = (version: string | null, board = 'Pico') => ({ board, version })
  const last = { latest: '1.10.0', firmware: { pico: {} } }
  expect(picoOffer(on('1.9.9'), '1.8.0', last)).toEqual({ newest: 'Install', packaged: null })
  expect(picoOffer(on('1.10.0'), '1.10.0', last)).toEqual({ newest: 'Reinstall', packaged: 'Reinstall' })
  expect(picoOffer(on('2.0.0'), '1.8.0', last)).toEqual({ newest: null, packaged: null })
  expect(picoOffer(on(null), '1.8.0', last)).toEqual({ newest: 'Install', packaged: 'Install' })
  expect(picoOffer(on('1.0.0', 'Pico 2'), '1.8.0', last)).toEqual({ newest: null, packaged: 'Install' })
  for (const none of [null, undefined]) expect(picoOffer(none, '1.8.0', last)).toEqual({ newest: null, packaged: null })
  expect(picoOffer(on('1.0.0'), undefined, null)).toEqual({ newest: null, packaged: null })
})

it('installs the newest firmware from GitHub only after a yes', async () => {
  const b = await open(found('1.8.1'), kvm('1.8.0'))
  expect(w.get('#pico-newest').text()).toBe('Install 1.8.1 from GitHub')
  expect(w.get('#pico-packaged').text()).toBe('Reinstall 1.8.0 of TapKVM')
  await w.get('#pico-newest').trigger('click')
  await answerConfirm(false)
  expect(jobs(b)).toEqual([])
  await w.get('#pico-newest').trigger('click')
  await answerConfirm(true)
  await flushPromises()
  expect(jobs(b).map((s) => s.body)).toEqual([{ action: 'newest' }])
})

it('reinstalls the firmware that comes with TapKVM without GitHub', async () => {
  const b = await open(null, kvm('1.8.0'))
  expect(w.find('#pico-newest').exists()).toBe(false)
  expect(w.get('#pico-kv').text()).toContain('not checked yet')
  await w.get('#pico-packaged').trigger('click')
  await answerConfirm(true)
  await flushPromises()
  expect(jobs(b).map((s) => s.body)).toEqual([{ action: 'update' }])
})

it('looks at GitHub and asks the Pico with one button', async () => {
  const b = await open(null, kvm('1.8.0'), ALL, { 'GET /api/update/github': found('1.8.1') })
  b.answers['GET /api/update'] = update(found('1.8.1'))
  await w.get('#pico-check').trigger('click')
  await flushPromises()
  expect(jobs(b).map((s) => s.body)).toEqual([{ action: 'check' }])
  expect(w.get('#pico-newest').text()).toBe('Install 1.8.1 from GitHub')
  expect(w.findAll('#pico-files a').map((a) => a.attributes('href'))).toEqual([file('1.8.1', 'pico').url, file('1.8.1', 'pico2').url])
})

it('blocks an install while somebody has control, and says who', async () => {
  await open(found('1.8.1'), kvm('1.8.0', { controller: { user: 'sam', since_s: 3 } }))
  expect(w.get('#pico-newest').attributes('disabled')).toBeDefined()
  expect(w.get('#pico-packaged').attributes('disabled')).toBeDefined()
  expect(w.get('#pico-card').text()).toContain('sam has control now')
})

it('gives no install button without the permission or without a Pico', async () => {
  await open(found('1.8.1'), kvm('1.8.0'), ['settings.view', 'system.manage'])
  expect(w.find('#pico-newest').exists() || w.find('#pico-packaged').exists()).toBe(false)
  w.unmount()
  await open(found('1.8.1'), { enabled: true, adapter: 'gadget', serial_port: '', firmware: { packaged: '1.8.0', busy: false, percent: null, asked: false, pico: null } })
  expect(w.find('#pico-newest').exists() || w.find('#pico-packaged').exists()).toBe(false)
  expect(w.get('#pico-setup').text()).toContain('Remote control')
})
