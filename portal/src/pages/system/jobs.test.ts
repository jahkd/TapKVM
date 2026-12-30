import { afterEach, expect, it, vi } from 'vitest'
import type { VueWrapper } from '@vue/test-utils'
import { flushPromises } from '@vue/test-utils'
import { answerConfirm, fakeBox, openPage } from '@/test/box'
import Jobs from './jobs.vue'

const job = (id: string, more = {}) => ({ id, title: id, what: '', choices: ['off', 'daily'], schedule: 'daily', set_perm: 'system.manage', run_perm: 'system.manage', can_run: true, history: [], ...more })
const updates = () => ({ job: { schedule: 'monthly' }, day: 'first-sunday', from: '03:00', to: '05:00', when: '', restart: { mode: 'ask' }, helper: {} })
const answers = () => ({
  'GET /api/jobs': { clock_trusted: true, jobs: [job('health'), job('reboot', { reboot: true }), job('system_updates')] } as unknown,
  'GET /api/jobs/system_updates': updates() as unknown,
  'GET /api/notices': { items: [], unread: 0 } as unknown,
  'POST /api/jobs/health/run': { task: 1 } as unknown,
  'POST /api/jobs/reboot/run': {} as unknown,
  'POST /api/jobs/system_updates/run': { task: 2 } as unknown,
  'POST /api/jobs/system_updates': {} as unknown,
})
const all = ['settings.view', 'system.manage', 'kvm.control']
let w: VueWrapper
afterEach(() => w.unmount())
const runs = (sent: { what: string }[]) => sent.filter((s) => s.what.endsWith('/run')).map((s) => s.what)
const button = (n: number) => w.findAll('#jb-table tbody button')[n]!

it('starts a job with Run now', async () => {
  const box = fakeBox(answers(), all)
  w = await openPage(Jobs)
  await button(0).trigger('click')
  await flushPromises()
  expect(runs(box.sent)).toEqual(['POST /api/jobs/health/run'])
})

it.each([[1, 'POST /api/jobs/reboot/run'], [2, 'POST /api/jobs/system_updates/run']])('asks before job %i starts', async (n, path) => {
  const box = fakeBox(answers(), all)
  w = await openPage(Jobs)
  await button(n).trigger('click')
  await answerConfirm(false)
  expect(runs(box.sent)).toEqual([])
  await button(n).trigger('click')
  await answerConfirm(true)
  expect(runs(box.sent)).toEqual([path])
})

it('shows no action to an account that may only look', async () => {
  fakeBox(answers(), ['settings.view'])
  w = await openPage(Jobs)
  expect(w.findAll('#jb-table button, #jb-table select, #su-form')).toEqual([])
  expect(w.text()).toContain('daily')
})

it('saves the day as a date, and refuses a wrong time', async () => {
  const box = fakeBox(answers(), all)
  w = await openPage(Jobs)
  await w.get('#su-nth').setValue('date')
  await w.get('#su-date').setValue(15)
  await w.get('#su-from').setValue('25:00')
  await w.get('#su-form').trigger('submit')
  await flushPromises()
  expect(w.get('#su-from').attributes('aria-invalid')).toBe('true')
  const saved = () => box.sent.filter((s) => s.what === 'POST /api/jobs/system_updates')
  expect(saved()).toEqual([])
  await w.get('#su-from').setValue('02:00')
  await w.get('#su-form').trigger('submit')
  await flushPromises()
  expect(saved()[0]!.body).toEqual({ every: 'monthly', from: '02:00', to: '05:00', restart: 'ask', day: '15' })
})

it('puts the old schedule back when the box refuses the new one', async () => {
  fakeBox({ ...answers(), 'POST /api/jobs/health': () => new Response('{"error":"no"}', { status: 403 }) }, all)
  w = await openPage(Jobs)
  const select = w.get('#jb-table select')
  await select.setValue('off')
  await flushPromises()
  expect((select.element as HTMLSelectElement).value).toBe('daily')
})

// ---- The card of the system updates
const run = (id: number, status = 'running', changes: unknown[] = []) => ({ id, status, step: 'install', message: '', notes: [], changes })
const card = (helper: unknown) => ({ ...updates(), helper })
const LOG = 'GET /api/jobs/system_updates/log'
const CARD = 'GET /api/jobs/system_updates'

it('shows each package with the version before and now', async () => {
  fakeBox({ ...answers(), [CARD]: card({ run: run(5, 'done', [{ name: 'openssl <b>', old: '3.5.1', new: '3.5.2' }, { name: 'new', new: '1' }, { name: 'gone', old: '2' }]) }) }, all)
  w = await openPage(Jobs)
  expect(w.findAll('#su-changes tbody tr').map((r) => r.findAll('td').map((c) => c.text()))).toEqual([['openssl <b>', '3.5.1', '3.5.2'], ['new', 'new package', '1'], ['gone', '2', 'removed']])
})

it.each([[{ error: 'no answer' }, 'Not known'], [{}, 'No run yet'], [{ running: true, run: run(5) }, 'so far'], [{ run: run(5, 'done') }, 'The last run changed no packages']])('says why the list of packages is empty: %o', async (helper, text) => {
  fakeBox({ ...answers(), [CARD]: card(helper) }, all)
  w = await openPage(Jobs)
  expect(w.get('#su-changes').text()).toContain(text)
})

it('has a log that follows the runs while it is open', async () => {
  vi.useFakeTimers()
  const box = fakeBox({ ...answers(), [CARD]: card({ running: true, run: run(5) }), [LOG]: { id: 5, lines: ['log of 5'], runs: [5] } }, all)
  w = await openPage(Jobs)
  const logs = () => box.sent.filter((s) => s.what === LOG).length
  expect([w.get('#su-log').text(), logs()]).toEqual(['No log yet.', 0])
  const details = w.get<HTMLDetailsElement>('#su-log-box')
  details.element.open = true
  await details.trigger('toggle')
  await flushPromises()
  expect(w.get('#su-log').text()).toBe('log of 5')
  await vi.advanceTimersByTimeAsync(5000)
  expect(logs(), 'nothing new').toBe(1)
  Object.assign(box.answers, { [CARD]: card({ run: run(5, 'done') }), [LOG]: { id: 5, lines: ['the end'], runs: [5] } })
  await vi.advanceTimersByTimeAsync(5000)
  expect([w.get('#su-log').text(), logs()]).toEqual(['the end', 2])
  vi.useRealTimers()
})

it('says that the box gives no answer during a run, and looks again', async () => {
  vi.useFakeTimers()
  const box = fakeBox({ ...answers(), [CARD]: card({ running: true, run: run(5) }) }, all)
  w = await openPage(Jobs)
  const state = () => [w.get('#su-chip').text(), w.get('#su-run').attributes('disabled') !== undefined]
  expect(state()).toEqual(['running…', true])
  Object.assign(box.answers, { [CARD]: () => new Response('{"error":"unavailable"}', { status: 503 }) })
  await vi.advanceTimersByTimeAsync(5000)
  expect(state()).toEqual(['no answer', true])
  Object.assign(box.answers, { [CARD]: card({ run: run(5, 'done') }) })
  await vi.advanceTimersByTimeAsync(5000)
  expect(state()).toEqual(['monthly', false])
  vi.useRealTimers()
})

it('keeps what a person typed while the page looks again', async () => {
  vi.useFakeTimers()
  fakeBox({ ...answers(), [CARD]: card({ running: true, run: run(5) }) }, all)
  w = await openPage(Jobs)
  await w.get('#su-from').setValue('04:00')
  await vi.advanceTimersByTimeAsync(5000)
  expect(w.get<HTMLInputElement>('#su-from').element.value).toBe('04:00')
  vi.useRealTimers()
})

it('offers the restart that the updates wait for, and asks first', async () => {
  const box = fakeBox({ ...answers(), [CARD]: { ...updates(), restart: { mode: 'ask', pending: { reason: 'a new kernel is installed' } } }, 'POST /api/jobs/system_updates/restart': {}, 'POST /api/jobs/system_updates/postpone': { after: 99 } }, all)
  w = await openPage(Jobs)
  expect(w.get('#su-wait').text()).toContain('a new kernel is installed')
  await w.get('#su-restart').trigger('click')
  await answerConfirm(false)
  expect(box.sent.map((s) => s.what)).not.toContain('POST /api/jobs/system_updates/restart')
  await w.get('#su-restart').trigger('click')
  await answerConfirm(true)
  expect(box.sent.map((s) => s.what)).toContain('POST /api/jobs/system_updates/restart')
  await w.get('#su-later').trigger('click')
  await flushPromises()
  expect(box.sent.find((s) => s.what.endsWith('/postpone'))?.body).toEqual({ until: 'window' })
})
