import { type VueWrapper, flushPromises, mount } from '@vue/test-utils'
import { afterEach, expect, it } from 'vitest'
import DialogHost from '@/components/DialogHost.vue'
import { closeDialogs } from '@/lib/ask'
import { confirmState } from '@/lib/dialogs'
import { session } from '@/lib/session'
import { answerConfirm, fakeBox, openPage } from '@/test/box'
import Clients from './clients.vue'

const pairing = { code: '123456', expires: 1, uri: 'tapkvm://pair?x', qr_svg: '<svg xmlns="http://www.w3.org/2000/svg"><script>1</' + 'script></svg>' }
const gone = 1_700_000_000_000
const reports = {
  user: 'ann', device_name: 'tablet', keep_connections: 10, keep_days: 30,
  connections: [
    { started: gone, ended: gone + 190_000, reports: 19, about: { app: 'TapKVM for Android 1.7.2', system: 'Android 14', playing: 'OpenH264 (software). The hardware failed: no picture came' }, findings: [{ level: 'warn', text: 'The device is too slow' }], snapshots: [{ at: gone, seconds: 6, kbps: 4100, sent_kbps: 4200, received: 180, shown: 150, dropped: 30, decode_ms: 31, hardware: false, longest_gap_ms: 90, sound_gaps: 0 }] },
    { started: gone - 9_000_000, ended: gone - 8_998_000, reports: 0, about: { app: 'TapKVM for Android 1.7.2' } },
  ],
}
const answers = () => ({
  'GET /api/users': [{ id: 1, username: 'ann', groups: [5], direct_perms: ['logs.view'], created: 1 }],
  'GET /api/devices': [{ id: 2, name: 'tv', platform: 'linux', username: 'ann', reports: 0 }, { id: 3, name: 'tablet', platform: 'android', username: 'ann', reports: 2 }],
  'POST /api/devices/3/reports': reports,
  'GET /api/session': { elevated_minutes: 20 },
  'GET /api/perms': { groups: [{ id: 5, name: 'Viewer', builtin: true, perms: [] }, { id: 6, name: 'Mine', perms: ['logs.view'] }], perms: [{ key: 'logs.view', category: 'Logs', label: 'See logs' }, { key: 'users.view', category: 'Users', label: 'See users' }] },
  'POST /api/clients': { username: 'tv-1', password: 'pw', pairing },
  'POST /api/users/1': { password: 'new', ended_sessions: 1 },
  'POST /api/groups': {},
})
let w: VueWrapper, host: VueWrapper
async function open(perms = ['users.view', 'users.manage', 'devices.manage']) {
  const box = fakeBox(answers(), perms)
  host = mount(DialogHost, { attachTo: document.body })
  w = await openPage(Clients)
  return box
}
afterEach(() => { w.unmount(); closeDialogs(); host.unmount() })
const press = async (text: string) => { await w.findAll('button').find((b) => b.text() === text)!.trigger('click'); await flushPromises() }

it('adds a client and shows the password and the code, with the QR code as a picture', async () => {
  const { sent } = await open()
  await w.get('#ac-name').setValue('tv 1')
  expect(w.get('#ac-user').text()).toBe('user name: tv-1')
  await w.get('#add-client').trigger('submit')
  await flushPromises()
  expect(sent.find((s) => s.what === 'POST /api/clients')!.body).toEqual({ name: 'tv 1', note: null, pairing: true })
  expect(host.text()).toContain('123456')
  expect(host.find('script').exists()).toBe(false)
  expect(host.get('.qr img').attributes('src')).toMatch(/^data:image\/svg/)
})

it('saves the groups and the extra permissions of a user', async () => {
  const { sent } = await open()
  await press('Access…')
  const ticks = host.findAll<HTMLInputElement>('input[type=checkbox]')
  expect(ticks.map((t) => t.element.checked)).toEqual([true, false, true, false])
  await ticks[1]!.setValue(true)
  await ticks[2]!.setValue(false)
  await host.get('form').trigger('submit')
  await flushPromises()
  expect(sent.find((s) => s.what === 'POST /api/users/1')!.body).toEqual({ groups: [5, 6], perms: [] })
})

it('makes a group', async () => {
  const { sent } = await open()
  await press('New group…')
  await host.get('[name=group_name]').setValue(' Night ')
  await host.findAll('input[type=checkbox]')[0]!.setValue(true)
  await host.get('form').trigger('submit')
  await flushPromises()
  expect(sent.find((s) => s.what === 'POST /api/groups')!.body).toEqual({ name: 'Night', description: '', perms: ['logs.view'] })
})

it('signs out the apps only when the person ticks it', async () => {
  const { sent } = await open()
  const bodies = () => sent.filter((s) => s.what === 'POST /api/users/1').map((s) => s.body.sign_out_apps)
  await press('Reset password')
  await answerConfirm(true)
  closeDialogs()
  await press('Reset password')
  confirmState.value!.ticked = true
  await answerConfirm(true)
  expect(bodies()).toEqual([false, true])
})

it('shows only the lists to an account that may only look', async () => {
  await open(['users.view'])
  expect(w.text()).toContain('ann')
  expect(w.findAll('button, form').map((b) => b.text())).toEqual(['Diagnostics']) // it shows, and changes nothing
})

it('shows the last connections of a device only after a request for them (D263)', async () => {
  const { sent } = await open(['users.view'])
  expect(w.findAll('.device-reports')).toHaveLength(1) // the other device shares nothing
  expect(sent.map((s) => s.what)).not.toContain('POST /api/devices/3/reports')
  session.elevatedUntil = Date.now() + 600_000
  await w.get('.device-reports').trigger('click')
  await flushPromises()
  const shown = [...document.querySelectorAll('.connection')].map((c) => c.textContent!)
  expect(shown).toHaveLength(2)
  for (const part of ['3 min', 'Check', 'no picture came', 'too slow', '25 of 30', 'software']) expect(shown[0]).toContain(part)
  for (const part of ['2 s', 'No report', '1.7.2']) expect(shown[1]).toContain(part)
  expect(document.body.textContent).toContain('the last 10 connections for 30 days')
})
