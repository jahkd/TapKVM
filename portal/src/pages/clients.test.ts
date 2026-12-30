import { type VueWrapper, flushPromises, mount } from '@vue/test-utils'
import { afterEach, expect, it } from 'vitest'
import DialogHost from '@/components/DialogHost.vue'
import { closeDialogs } from '@/lib/ask'
import { confirmState } from '@/lib/dialogs'
import { answerConfirm, fakeBox, openPage } from '@/test/box'
import Clients from './clients.vue'

const pairing = { code: '123456', expires: 1, uri: 'tapkvm://pair?x', qr_svg: '<svg xmlns="http://www.w3.org/2000/svg"><script>1</' + 'script></svg>' }
const answers = () => ({
  'GET /api/users': [{ id: 1, username: 'ann', groups: [5], direct_perms: ['logs.view'], created: 1 }],
  'GET /api/devices': [{ id: 2, name: 'tv', platform: 'linux', username: 'ann' }],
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
  expect(w.findAll('button, form')).toHaveLength(0)
})
