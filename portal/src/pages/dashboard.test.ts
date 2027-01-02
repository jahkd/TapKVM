import { type VueWrapper, flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import ViewerDialog from '@/components/ViewerDialog.vue'
import { closeDialogs, openDialogs } from '@/lib/ask'
import { copyProtection } from '@/lib/protection'
import { session } from '@/lib/session'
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
  'GET /api/jobs': { jobs: [{ id: 'backup', title: 'Scheduled backup', schedule: 'off', ok: null, last: null, next: null }, { id: 'packages', title: 'Check for package updates', schedule: 'daily', ok: true, last: 5, next: 9e9, result: '3 updates available' }] },
  'GET /api/firewall': { enabled: false, active: false, auto: [], custom: [] }, 'GET /api/tunnel': { enabled: false, helper: {} }, 'GET /api/kvm': { enabled: false },
  'GET /api/health': { worst: 'ok', checked: 5, items: [{ title: 'Disk', status: 'ok' }] }, 'GET /api/audit?limit=6': [{ id: 1, ts: 1, actor: 'ann', action: 'login', result: 'ok' }],
  'GET /api/compliance': { checks: [{ id: 'a', title: 'Firewall', status: 'fail', criteria: 'CC6.6' }, { id: 'b', title: 'Backups', status: 'pass', criteria: 'A1.2' }] },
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
  it('shows the overview to an account that may see it', async () => {
    box = fakeBox(answers(), [...ALL, 'settings.view', 'audit.view', 'compliance.view'])
    w = await openPage(Dashboard)
    expect(w.get('#dw-checks').text()).toContain('1 of 2 OK')
    expect(w.get('#dw-checks').text()).toContain('Firewall')
    expect(w.get('#dw-access').text()).toContain('firewall off')
    expect(w.get('#dw-updates').text()).toContain('3 updates available')
    expect(w.get('#dw-backup').text()).toContain('no schedule')
    expect(w.get('#dw-trail').text()).toContain('login')
    for (const id of ['#dw-health', '#dw-control', '#dw-jobs', '#dw-alerts']) expect(w.find(id).exists(), id).toBe(true)
  })
  it('asks for no data that the account may not see', async () => {
    box = fakeBox(answers(), ['dashboard.view'])
    w = await openPage(Dashboard)
    for (const id of ['#dw-checks', '#dw-access', '#dw-updates', '#dw-backup', '#dw-jobs', '#dw-control', '#dw-trail']) expect(w.find(id).exists(), id).toBe(false)
    const asked = box.sent.map((s) => s.what)
    for (const url of ['/api/jobs', '/api/firewall', '/api/tunnel', '/api/kvm', '/api/compliance', '/api/audit?limit=6']) expect(asked).not.toContain(`GET ${url}`)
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
  it('shows the device of a viewer only after a request for it', async () => {
    box = fakeBox({ ...answers(), 'GET /api/viewers': [{ id: 7, user: 'ann', device_name: 'Tablet', details: true }, { id: 8, user: 'bob', device_name: 'Old', details: false }], 'GET /api/session': { elevated_minutes: 20 }, 'POST /api/viewers/7/details': { user: 'ann', device_name: 'Tablet', app: 'TapKVM for Android 1.7.1', system: 'Android 14', playing: 'OpenH264 (software). The hardware failed: no picture', hardware: 'Hardware selected', stream: { refused: 0, findings: [{ level: 'warn', text: 'The device is too slow' }], snapshots: [{ at: 1_700_000_000_000, seconds: 10, kbps: 4100, sent_kbps: 4200, received: 300, shown: 250, dropped: 50, decode_ms: 31, hardware: false, longest_gap_ms: 90, sound_gaps: 2 }] } } }, ALL)
    w = await openPage(Dashboard)
    expect(w.findAll('.viewer-details')).toHaveLength(1) // an older app told nothing
    expect(box.sent.map((s) => s.what)).not.toContain('POST /api/viewers/7/details')
    session.elevatedUntil = Date.now() + 600_000
    await w.get('.viewer-details').trigger('click')
    await flushPromises()
    const { first, again } = openDialogs.value[0]!.props as any
    closeDialogs()
    const dialog = mount(ViewerDialog, { props: { first, again } })
    const text = dialog.text()
    expect(dialog.get('.vd-table tbody').text()).toContain('25 of 30')
    for (const part of ['too slow', '4.1 Mbps', '4.2 Mbps', '31.0 ms, software']) expect(text).toContain(part)
    await dialog.get('#vd-refresh').trigger('click')
    await flushPromises()
    expect(box.sent.filter((s) => s.what === 'POST /api/viewers/7/details')).toHaveLength(2) // each look is a request, so each is in the audit trail
    dialog.unmount()
    for (const part of ['Tablet', 'TapKVM for Android 1.7.1', 'Android 14', 'no picture', 'Hardware selected']) expect(text).toContain(part)
  })
  it('disconnects a viewer', async () => {
    w = await openPage(Dashboard)
    await w.get('#viewers-table button').trigger('click')
    await flushPromises()
    expect(box.sent.map((s) => s.what)).toContain('POST /api/viewers/v1/kick')
  })
})
