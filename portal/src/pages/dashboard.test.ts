import { type VueWrapper, flushPromises } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { copyProtection } from '@/lib/protection'
import { poll, status } from '@/lib/status'
import { fakeBox, openPage } from '@/test/box'
import Dashboard from './dashboard.vue'

const ALL = ['dashboard.view', 'users.view', 'devices.manage', 'input.control', 'recording.manage', 'settings.manage']
const sample = (cpu: number | null) => ({ cpu, cores: [10, 95], load: [0.5, 0.4, 0.3], temp_c: 51.26, mem_used_mb: 250, mem_total_mb: 1000, swap_total_mb: 0, tapkvm_rss_mb: 40, net: [{ iface: 'eth0', rx: 1000, tx: 200 }, { iface: 'wlan0', rx: 0, tx: 0 }], disks: [{ name: 'data', total: 100, free: 40 }] })
const stat = {
  stream: { input: 'lost', audio: 'paused', auto_quality: true }, input: { hint: 'Check the cable', backend: 'v4l2', encoder: 'x264', restarts: 0 }, video: { width: 1280, height: 720, fps: 30, bitrate_kbps: 2500, codec: 'h264' },
  quality: { level: 1, ladder: [1, 2, 3], budget_kbps: 5000, effective_budget_kbps: 5000 }, viewers: 0, max_viewers: 4, audio: {}, wifi: { wifi_present: false }, storage: {}, events_24h: {},
  system: { uptime_s: 100, throttled_flags: [] }, server: { uptime_s: 50, fingerprint: 'AA:BB' }, clock: { trusted: true, synced: true }, recording: { active: false }, backup: { reminder: true },
}
const answers = () => ({
  'GET /api/system/stats': { samples: [sample(null), sample(42)], history_max: 720, uptime_s: 90_000, info: { hostname: 'box', cores: 2, arch: 'aarch64', version: '1', board: 'pi' } },
  'GET /api/viewers': [{ id: 'v1', user: 'ann', device_name: 'Phone', ip: '192.0.2.4', connected_at: 1, bytes_sent: 5 }], 'POST /api/viewers/v1/kick': {},
  'GET /api/connected': { hdmi: { hint: 'no cable' }, usb_host_link: [], viewers: 0, usb: [], network: [{ ip: '192.0.2.9', interface: 'eth0' }] },
  'GET /api/tools': { tools: [] }, 'GET /api/system/hardware': { interfaces: [{ name: 'eth0', kind: 'ethernet', state: 'up', addresses: ['192.0.2.1', 'fe80::1'] }, { name: 'docker0', kind: 'virtual', state: 'down' }], disks: [] },
  'POST /api/recording/start': { active: true }, 'POST /api/recording/stop': { active: false }, 'GET /api/status': { ...stat, me: { perms: ALL, build: {} }, server: { ...stat.server, version: '1' }, recording: { active: true } }, 'POST /api/system/flush': 'Unchanged',
})
let box: ReturnType<typeof fakeBox>
let w: VueWrapper
beforeEach(() => { box = fakeBox(answers(), ALL); status.value = stat as any })
afterEach(() => { w?.unmount(); status.value = null as any })

describe('copy protection (D258)', () => {
  it.each([
    ['locked', 'tc358743', false, 'Not protected'],
    ['locked', 'tc358743', true, 'Protected (HDCP): turn HDCP off on the source'],
    ['lost', 'tc358743', true, 'Protected (HDCP): turn HDCP off on the source'],
    ['locked', 'tc358743', null, 'Not known yet'],
    ['locked', 'uvc', null, 'The capture device does not tell'],
    ['locked', 'hdmirx', undefined, 'The capture device does not tell'],
    ['lost', 'tc358743', false, null],
    ['lost', 'uvc', null, null],
    ['locked', 'test', null, null],
  ])('%s, %s, %s: %s', (state, backend, value, text) => expect(copyProtection(state, { backend, protected: value })).toBe(text))
})

describe('dashboard', () => {
  it('shows the state of the box', async () => {
    w = await openPage(Dashboard)
    expect(w.get('#d-input').text()).toBe('No signal / recovering')
    expect(w.get('#d-banners').text()).toContain('Check the cable')
    expect(w.get('#d-banners').text()).toContain('No backup in the last 30 days')
    expect(w.get('#d-mode').text()).toBe('720p30')
    expect(w.get('#st-cpu').text()).toBe('42 %')
    expect(w.get('#st-mem').text()).toBe('25 %')
    expect(w.findAll('#st-net > div')).toHaveLength(1) // only the interface with traffic
    expect(w.get('#dw-if-table').text()).not.toContain('docker0')
  })
  it('shows only what the account may do', async () => {
    box = fakeBox(answers(), ['dashboard.view'])
    w = await openPage(Dashboard)
    for (const id of ['#dw-viewers', '#btn-rescan', '#rec-toggle', '#btn-flush']) expect(w.find(id).exists()).toBe(false)
    expect(box.sent.map((s) => s.what)).not.toContain('GET /api/viewers')
  })
  it('keeps the recording button after an old status', async () => {
    w = await openPage(Dashboard)
    await w.get('#rec-toggle').trigger('click')
    await flushPromises()
    const on = w.get('#rec-toggle').text()
    poll.shown = 0 // this status is from before the click
    status.value = { ...stat } as any
    await flushPromises()
    expect(w.get('#rec-toggle').text()).toBe(on)
    expect(on).toMatch(/stop/i)
  })
  it('disconnects a viewer', async () => {
    w = await openPage(Dashboard)
    await w.get('#viewers-table button').trigger('click')
    await flushPromises()
    expect(box.sent.map((s) => s.what)).toContain('POST /api/viewers/v1/kick')
  })
})
