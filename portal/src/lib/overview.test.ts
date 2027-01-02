import { describe, expect, it } from 'vitest'
import { accessCard, backupCard, controlCard, healthCard, jobsCard, updatesCard } from './overview'

const when = (s: number) => `t${s}`
const row = (c: { rows: [string, unknown][] }, name: string) => c.rows.find(([k]) => k === name)?.[1]

describe('jobs', () => {
  const ok = { id: 'health', title: 'Health', schedule: 'hourly', ok: true, last: 5, next: 30 }
  it('names the next job and the ones that failed', () => {
    const c = jobsCard([ok, { ...ok, id: 'b', title: 'Backup', ok: false, next: 20, result: 'no space' }, { ...ok, id: 'c', title: 'Old', next: 3 }], 10, when)
    expect(c.chip).toEqual(['1 failed', 'err'])
    expect(c.failed.map((j) => j.id)).toEqual(['b'])
    expect(row(c, 'Next')).toBe('Backup, t20')
  })
  it('does not call a job failed that is off or never ran', () => {
    expect(jobsCard([{ ...ok, ok: false, schedule: 'off' }, { ...ok, ok: false, last: null }], 10, when).chip).toEqual(['all OK', 'ok'])
    expect(jobsCard([{ ...ok, running: true }], 10, when).chip).toEqual(['1 running', 'warn'])
  })
})
describe('updates', () => {
  const job = (id: string, result: string, ok = true) => ({ id, schedule: 'daily', ok, last: 5, result })
  // The texts are those of jobs.rs.
  it.each([
    ['up to date (newest release 1.8.0)', 'everything is up to date', 'up to date'],
    ['TapKVM 1.9.0 is available (System → Maintenance → Update TapKVM)', 'everything is up to date', 'available'],
    ['TapKVM 1.9.0 is out, but has no package for this device', 'everything is up to date', 'available'],
    ['up to date (newest release 1.8.0)', '12 updates available', 'available'],
    ['up to date (newest release 1.8.0)', '1 update available', 'available'],
  ])('%s, %s: %s', (own, system, chip) => expect(updatesCard([job('update_check', own), job('packages', system)], '1.8.0', when).chip[0]).toBe(chip))
  it('does not say up to date without a check, or after one that failed', () => {
    expect(updatesCard([], '1', when).chip[0]).toBe('not checked')
    expect(updatesCard([job('packages', 'no network', false)], '1', when).chip[0]).toBe('check failed')
  })
})
it('says when no backup is scheduled, and when one failed', () => {
  const b = { id: 'backup', schedule: 'daily', ok: true, last: 5, next: 9 }
  expect(backupCard(b, when)!.chip[0]).toBe('scheduled')
  expect(backupCard({ ...b, schedule: 'off' }, when)!.chip[0]).toBe('no schedule')
  expect(backupCard({ ...b, ok: false }, when)!.chip[0]).toBe('failed')
  expect(row(backupCard({ ...b, schedule: 'off', last: null }, when)!, 'Last')).toBe('never')
  expect(backupCard(undefined, when)).toBe(null)
})
it('shows the worst fact about the network first', () => {
  const fw = { enabled: true, active: true, auto: [1, 2], custom: [], ssh_port: 22 }
  const up = { enabled: true, host: 'kvm.example.com', helper: { connected: true, foreign_routes: [] } }
  const chip = (f: any, t: any) => accessCard(f, t)?.chip[0]
  expect(chip(fw, up)).toBe('protected')
  expect(row(accessCard(fw, up)!, 'Firewall')).toBe('on, 3 open ports')
  expect(chip({ ...fw, enabled: false }, up)).toBe('firewall off')
  expect(chip({ ...fw, active: false }, up)).toBe('firewall not in force')
  expect(chip(fw, { ...up, helper: { connected: false } })).toBe('tunnel not connected')
  expect(chip({ ...fw, enabled: false }, { ...up, helper: { connected: true, foreign_routes: ['ssh://localhost:22'] } })).toBe('unknown route')
  expect(accessCard(undefined, undefined)).toBe(null)
})
it('counts the health checks and names the bad ones', () => {
  const c = healthCard({ worst: 'warn', checked: 5, items: [{ title: 'Disk', status: 'ok' }, { title: 'SD card', status: 'warn' }] }, when)
  expect([c.chip[0], row(c, 'Checks'), row(c, 'SD card')]).toEqual(['warning', '1 of 2 OK', 'warning'])
  expect(healthCard({ items: [] }, when).chip[0]).toBe('not checked')
})
it('says who controls the source, and if the adapter needs firmware', () => {
  const k = { enabled: true, available: true, adapter: 'pico', adapters: [{ id: 'pico', label: 'Raspberry Pi Pico' }], mouse_mode: 'relative', firmware: { pico: { version: '1.7.1', packaged: '1.8.0', current: false } } }
  const c = controlCard(k)
  expect([c.chip[0], row(c, 'Connected with'), row(c, 'Firmware')]).toEqual(['ready', 'Raspberry Pi Pico', '1.7.1 (1.8.0 is ready)'])
  expect(controlCard({ ...k, controller: { user: 'ann', ip: '192.0.2.4' } }).chip[0]).toBe('in use')
  expect(controlCard({ ...k, available: false, note: 'no cable' }).chip[0]).toBe('not ready')
  expect(controlCard({ enabled: false }).chip[0]).toBe('off')
})
