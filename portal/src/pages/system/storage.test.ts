import { type VueWrapper, flushPromises, mount } from '@vue/test-utils'
import { afterEach, expect, it } from 'vitest'
import DialogHost from '@/components/DialogHost.vue'
import { closeDialogs } from '@/lib/ask'
import { session } from '@/lib/session'
import { status } from '@/lib/status'
import { answerConfirm, fakeBox, openPage } from '@/test/box'
import Storage from './storage.vue'

const backup = (name: string, more = {}) => ({ name, created: 1, kind: 'manual', version: '1.6.1', size: 5, encrypted: true, this_device: true, ...more })
const answers = () => ({
  'GET /api/storage/locations': { locations: [{ path: '/var/lib/tapkvm/storage', label: 'This device', available: true, wears: true }, { path: '/mnt/tapkvm/nas', label: 'nas', available: true }, { path: '/run/ram', label: 'Memory', kind: 'ram', available: true }] },
  'GET /api/usb': { volumes: [] },
  'GET /api/shares': { shares: [] },
  'GET /api/backups': { backups: [backup('here.tapkvmbak'), backup('other.tapkvmbak', { this_device: false, recovery: true })], dir: '/x', recovery_set: false },
  'GET /api/recording?offset=0&limit=50': { status: { active: false }, dir: '/mnt/tapkvm/nas/films', dir_ok: true, files: [] },
  'GET /api/session': { elevated_minutes: 5 },
  'POST /api/backups/restore': { token: 'tok', default_identity: 'keep', report: {} },
  'POST /api/backups/restore/apply': {},
  'POST /api/shares': {},
  'POST /api/backup/schedule': {},
  'POST /api/recording/start': (b: any) => (b.risk_ack ? {} : new Response(JSON.stringify({ error: 'wear', code: 'risk_required', risk: 'sd_wear', reason: 'It wears the card.' }), { status: 409 })),
}) as Record<string, unknown>
const all = ['dashboard.view', 'settings.view', 'settings.manage', 'system.manage', 'security.manage', 'recording.manage']
let w: VueWrapper, host: VueWrapper
async function open(perms = all) {
  const box = fakeBox(answers(), perms)
  session.elevatedUntil = Date.now() + 600_000
  status.value = { backup: { schedule: 'daily', dir: '/mnt/tapkvm/nas/old', keep: 3 } }
  host = mount(DialogHost, { attachTo: document.body })
  w = await openPage(Storage)
  return box
}
const body = (sent: any[], what: string) => sent.find((s) => s.what === what)?.body
afterEach(() => { w.unmount(); closeDialogs(); host.unmount() })

it('restores in two steps, and keeps the accounts of this device', async () => {
  const { sent } = await open()
  await w.findAll('#bk-table tbody tr')[0]!.findAll('button')[1]!.trigger('click')
  await flushPromises()
  expect(body(sent, 'POST /api/backups/restore')).toEqual({ name: 'here.tapkvmbak', passphrase: null })
  await host.get('form').trigger('submit')
  expect(body(sent, 'POST /api/backups/restore/apply')).toBeUndefined()
  await host.get('input[name=sure]').setValue(true)
  await host.get('form').trigger('submit')
  await flushPromises()
  expect(body(sent, 'POST /api/backups/restore/apply')).toEqual({ token: 'tok', identity: 'keep' })
})

it('asks for the passphrase of a backup from another device', async () => {
  const { sent } = await open()
  await w.findAll('#bk-table tbody tr')[1]!.findAll('button')[1]!.trigger('click')
  await flushPromises()
  expect(sent.some((s) => s.what === 'POST /api/backups/restore')).toBe(false)
  await host.get('input[type=password]').setValue('a long passphrase')
  await host.get('form').trigger('submit')
  await flushPromises()
  expect(body(sent, 'POST /api/backups/restore').passphrase).toBe('a long passphrase')
})

it('shows the saved schedule and saves the folder in its location', async () => {
  const { sent } = await open()
  expect((w.get('#bk-loc').element as HTMLSelectElement).value).toBe('/mnt/tapkvm/nas')
  expect(w.get('#bk-loc').text()).not.toContain('Memory')
  await w.get('#bk-sub').setValue('new/place')
  await w.get('#bk-sched').trigger('submit')
  await flushPromises()
  expect(body(sent, 'POST /api/backup/schedule')).toEqual({ schedule: 'daily', dir: '/mnt/tapkvm/nas/new/place', keep: 3 })
})

it('asks about the wear of the card before it records', async () => {
  const { sent } = await open()
  await w.get('#rec-form').trigger('submit')
  await answerConfirm(true)
  expect(sent.filter((s) => s.what === 'POST /api/recording/start').map((s) => s.body.risk_ack)).toEqual([undefined, 'sd_wear'])
  expect(sent.find((s) => s.what === 'POST /api/recording/start')!.body.dir).toBe('/mnt/tapkvm/nas/films')
})

it('adds an NFS share without the fields of SMB', async () => {
  const { sent } = await open()
  await w.get('#sh-add').trigger('click')
  await flushPromises()
  await host.get('select[name=kind]').setValue('nfs')
  expect(host.find('input[name=share_login]').exists()).toBe(false)
  await host.get('input[name=share_name]').setValue('nas2')
  await host.get('input[name=server]').setValue('192.0.2.7')
  await host.get('input[name=path_nfs]').setValue('export')
  await host.get('form').trigger('submit')
  expect(host.text()).toContain('Starts with /')
  await host.get('input[name=path_nfs]').setValue('/export')
  await host.get('form').trigger('submit')
  await flushPromises()
  expect(body(sent, 'POST /api/shares')).toEqual({ share: { name: 'nas2', kind: 'nfs', server: '192.0.2.7', path: '/export', username: '', domain: '', version: '', read_only: false, encrypt: false }, password: null })
})

it('shows no action to an account that may only look', async () => {
  await open(['dashboard.view', 'settings.view'])
  expect(w.findAll('.btn-danger, .btn-primary, form').length).toBe(0)
})
