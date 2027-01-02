import { flushPromises } from '@vue/test-utils'
import { beforeEach, describe, expect, it } from 'vitest'
import { toasts } from '@/lib/dialogs'
import { session } from '@/lib/session'
import { answerConfirm, fakeBox, openPage } from '@/test/box'
import Network from './network.vue'

const rule = { port: 8080, proto: 'tcp', from: '', note: 'web' }
const answers = () => ({
  'GET /api/wifi': { mode: 'client', ssid: 'home', signal: 60, networks: [{ ssid: 'home', signal: 60, security: 'WPA2', saved: true }], saved: ['home'], hotspot_ssid: 'TapKVM-1234', wifi_choice: 'on', bluetooth: true },
  'POST /api/wifi/connect': {}, 'POST /api/network/radio': {}, 'POST /api/hotspot': {},
  'GET /api/firewall': { available: true, backend: 'nftables', enabled: true, active: true, ssh_port: 22, auto: [{ port: 443, proto: 'tcp', note: 'admin page' }], custom: [rule] },
  'POST /api/firewall': {}, 'POST /api/firewall/confirm': {},
  'GET /api/tunnel': { enabled: true, host: 'kvm.example.com', helper: { available: true, configured: true, running: true, connected: true, version: '1' } },
  'GET /api/admin-page': { remote: false },
})
let box: ReturnType<typeof fakeBox>
const bodies = (what: string) => box.sent.filter((s) => s.what === what).map((s) => s.body)
beforeEach(() => { toasts.splice(0); box = fakeBox(answers(), ['settings.view', 'network.manage', 'security.manage']) })

describe('network settings', () => {
  it('shows the tunnel to an account that may only look, without an error', async () => {
    box = fakeBox(answers(), ['settings.view'])
    const w = await openPage(Network)
    expect(w.get('#rt-state').text()).toContain('connected')
    expect(box.sent.some((s) => s.what === 'GET /api/admin-page')).toBe(false)
    expect(toasts).toEqual([])
    for (const id of ['#rt-form', '#rt-off', '#fw-toggle', '#w-scan', '#h-form', '#wr-form']) expect(w.find(id).exists()).toBe(false)
  })
  it('names a route from Cloudflare that is not from TapKVM', async () => {
    const a = answers()
    expect((await openPage(Network)).find('#rt-foreign').exists()).toBe(false)
    const t = a['GET /api/tunnel']
    box = fakeBox({ ...a, 'GET /api/tunnel': { ...t, helper: { ...t.helper, foreign_routes: ['ssh://localhost:22'] } } }, ['settings.view'])
    const w = await openPage(Network)
    expect(w.get('#rt-state').text()).toContain('unknown route from Cloudflare')
    expect(w.get('#rt-foreign').text()).toContain('ssh://localhost:22')
  })
  it('turns the firewall off only after a yes', async () => {
    const w = await openPage(Network)
    await w.get('#fw-toggle').trigger('click')
    await answerConfirm(false)
    expect(bodies('POST /api/firewall')).toEqual([])
  })
  it('asks before a new rule replaces the same one', async () => {
    session.elevatedUntil = Date.now() + 60_000
    const w = await openPage(Network)
    await w.get('#fw-port').setValue(8080)
    await w.get('#fw-note-text').setValue('other')
    await w.get('#fw-add').trigger('submit')
    await answerConfirm(true)
    expect(bodies('POST /api/firewall')).toEqual([{ enabled: true, rules: [{ ...rule, note: 'other' }] }])
    expect(bodies('POST /api/firewall/confirm')).toHaveLength(1)
  })
  it('gives the one reason why Bluetooth is not available', async () => {
    const why = 'the serial port of Bluetooth is in use for the keyboard and mouse adapter'
    const a = answers()
    box = fakeBox({ ...a, 'GET /api/wifi': { ...a['GET /api/wifi'], bluetooth: null, bluetooth_unavailable: why } }, ['settings.view', 'network.manage'])
    const w = await openPage(Network)
    expect(w.get('#bt-state').text()).toBe(`Bluetooth is not available: ${why}.`)
    expect(w.find('#bt-toggle').exists()).toBe(false)
  })
  it('joins a network from the list, also with the keyboard', async () => {
    const w = await openPage(Network)
    const net = w.get('#w-list .net')
    expect(net.element.tagName).toBe('BUTTON')
    await net.trigger('click')
    await w.get('#w-pass').setValue('long enough')
    await w.get('#w-form').trigger('submit')
    await answerConfirm(true)
    expect(bodies('POST /api/wifi/connect')).toEqual([{ ssid: 'home', password: 'long enough', hidden: false }])
    expect((w.get('#w-pass').element as HTMLInputElement).value).toBe('')
  })
  it('refuses two different hotspot passwords, under the second field', async () => {
    const w = await openPage(Network)
    await w.get('#h-pass').setValue('password-one')
    await w.get('#h-pass2').setValue('password-two')
    await w.get('#h-form').trigger('submit')
    await flushPromises()
    expect(w.get('#h-form').text()).toContain('The two passwords do not match')
    expect(bodies('POST /api/hotspot')).toEqual([])
  })
  it('warns before Wi-Fi goes off', async () => {
    const w = await openPage(Network)
    await w.get('#wr-choice').setValue('off')
    await w.get('#wr-form').trigger('submit')
    await answerConfirm(true)
    expect(bodies('POST /api/network/radio')).toEqual([{ wifi: 'off' }])
  })
  it('says why the hotspot is not available', async () => {
    box.answers['GET /api/wifi'] = { mode: 'client', hotspot_available: false, hotspot_unavailable: 'no Wi-Fi' }
    const w = await openPage(Network)
    expect(w.get('#h-unavailable').text()).toBe('Not available: no Wi-Fi.')
    expect(w.get('#h-form fieldset').attributes('disabled')).toBeDefined()
  })
})
