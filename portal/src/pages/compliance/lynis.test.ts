import { type VueWrapper, flushPromises } from '@vue/test-utils'
import { afterEach, expect, it, vi } from 'vitest'
import { fakeBox, openPage } from '@/test/box'
import Lynis from './lynis.vue'

const finding = (id: string, kind = 'warning') => ({ id, kind, text: `text of ${id}`, details: '', solution: '' })
const report = (more: Record<string, unknown> = {}): any => ({ installed: true, running: false, accepted: {}, scans: [], jobs: {}, compare: {}, report: { meta: { hardening_index: 70 }, findings: [finding('KRNL-1')], handled: [{ ...finding('SSH-1'), why: 'TapKVM needs <b> this' }], tests_executed: 200 }, ...more })
let w: VueWrapper
afterEach(() => { w.unmount(); vi.useRealTimers() })

it('shows what TapKVM handles, with the reason and without an action', async () => {
  fakeBox({ 'GET /api/lynis': report(), 'GET /api/tools': { tools: [] } }, ['compliance.view', 'compliance.fix'])
  w = await openPage(Lynis)
  expect(w.text()).toContain('KRNL-1')
  await w.findAll('button').find((b) => b.text().startsWith('Handled by TapKVM'))!.trigger('click')
  expect(w.text()).toContain('SSH-1')
  expect(w.text()).toContain('TapKVM needs <b> this')
  expect(w.text()).not.toContain('KRNL-1')
  expect(w.findAll('button').map((b) => b.text())).not.toContain('Accept risk…')
})

it('follows a scan and stops when the page closes', async () => {
  vi.useFakeTimers()
  const box = fakeBox({ 'GET /api/lynis': report({ running: true }), 'GET /api/tools': { tools: [] } }, ['compliance.view'])
  const looks = () => box.sent.filter((s) => s.what === 'GET /api/lynis').length
  w = await openPage(Lynis)
  await vi.advanceTimersByTimeAsync(15_500)
  expect(looks()).toBe(2)
  box.answers['GET /api/lynis'] = report()
  await vi.advanceTimersByTimeAsync(15_500)
  await vi.advanceTimersByTimeAsync(60_000)
  expect(looks(), 'the scan ended').toBe(3)
  box.answers['GET /api/lynis'] = report({ running: true })
  w.unmount()
  w = await openPage(Lynis)
  w.unmount()
  const n = looks()
  await vi.advanceTimersByTimeAsync(60_000)
  await flushPromises()
  expect(looks()).toBe(n)
  w = await openPage(Lynis)
})

it('goes back to the newest report after a scan that the person started', async () => {
  vi.useFakeTimers()
  const old = report({ history: [{ id: 3 }, { id: 2 }], selected: 2 })
  const box = fakeBox({ 'GET /api/lynis': report({ history: old.history }), 'GET /api/lynis?report=2': old, 'GET /api/tools': { tools: [] }, 'POST /api/compliance/fix': {} }, ['compliance.view', 'compliance.fix'])
  w = await openPage(Lynis)
  await w.findAll('button').filter((b) => b.text() === 'View').at(-1)!.trigger('click')
  await flushPromises()
  box.answers['GET /api/lynis'] = report({ running: true })
  await w.findAll('button').find((b) => b.text() === 'Run scan')!.trigger('click')
  await vi.advanceTimersByTimeAsync(3100)
  expect(box.sent.at(-1)!.what).toBe('GET /api/lynis')
})
