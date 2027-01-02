import { type VueWrapper, flushPromises } from '@vue/test-utils'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { fakeBox, openPage } from '@/test/box'
import Logs from './logs.vue'

class Live {
  static all: Live[] = []
  readyState = 1
  onmessage?: (m: { data: string }) => void
  onerror?: () => void
  onopen?: () => void
  close = vi.fn<() => void>()
  constructor(public url: string) { Live.all.push(this) }
  say(e: unknown) { this.onmessage?.({ data: JSON.stringify(e) }) }
}
const ev = (id: number, level = 'info', message = `m${id}`) => ({ id, ts: 1000, level, source: 'net', message })
const answers = {
  'GET /api/events?level=info&q=&limit=300': Array.from({ length: 300 }, (_, i) => ev(301 - i)),
  'GET /api/events?level=info&q=&limit=300&before=1000%3A2': [ev(1)],
  'GET /api/events?level=error&q=&limit=300': [],
  'GET /api/audit/verify': { ok: false, first_bad_id: 7 },
  'GET /api/audit?q=&limit=300': [{ id: 9, ts: 1, actor: 'ann', ip: '', action: 'login', target: '', result: 'denied' }],
}
let w: VueWrapper
beforeEach(() => { Live.all = []; vi.stubGlobal('EventSource', Live) })
afterEach(() => w.unmount())
const rows = () => w.findAll('#lg-list .ev').map((r) => r.text())

it('loads older events from the last row, also when rows have the same time', async () => {
  const box = fakeBox(answers, ['logs.view'])
  w = await openPage(Logs)
  const older = async () => { await w.get('#lg-pages .page-next').trigger('click'); await flushPromises() }
  expect(rows()).toHaveLength(100)
  expect(w.get('#lg-pages').text()).toContain('1–100 of 300 or more')
  await older(); await older()
  expect(box.sent.filter((s) => s.what.includes('before='))).toEqual([])
  await older()
  expect(rows()).toHaveLength(1)
  expect(rows()[0]).toContain('m1')
  expect(w.get('#lg-pages .page-next').attributes('disabled')).toBeDefined()
})

it('keeps an older page still while live events come, and a search starts at the newest', async () => {
  fakeBox({ ...answers, 'GET /api/events?level=error&q=&limit=300': [ev(1, 'error')] }, ['logs.view'])
  w = await openPage(Logs)
  await w.get('#lg-pages .page-next').trigger('click')
  await flushPromises()
  const before = rows()
  Live.all.at(-1)!.say(ev(900))
  await flushPromises()
  expect(rows()).toEqual(before)
  await w.get('#lg-level').setValue('error')
  await flushPromises()
  expect(rows()).toHaveLength(1)
  expect(w.find('#lg-pages').exists()).toBe(false)
})

it('adds a live event only when the filter shows it, and ends with the page', async () => {
  fakeBox(answers, ['logs.view'])
  w = await openPage(Logs)
  await w.get('#lg-level').setValue('error')
  await flushPromises()
  const live = Live.all.at(-1)!
  live.say(ev(4, 'warn')); live.say(ev(5, 'error'))
  await flushPromises()
  expect(rows()).toHaveLength(1)
  expect(Live.all[0]!.close).toHaveBeenCalled()
  w.unmount()
  expect(live.close).toHaveBeenCalled()
})

it('says that live updates stopped, and clears the tick', async () => {
  fakeBox(answers, ['logs.view'])
  w = await openPage(Logs)
  Live.all[0]!.readyState = 2
  Live.all[0]!.onerror!()
  await flushPromises()
  expect(w.get('#lg-live-note').text()).toContain('stopped')
  expect((w.get('#lg-live').element as HTMLInputElement).checked).toBe(false)
  await w.get('#lg-live').setValue(true)
  expect(Live.all).toHaveLength(2)
})

it('shows a broken audit chain, and only the lists that the account may see', async () => {
  const { sent } = fakeBox(answers, ['audit.view'])
  w = await openPage(Logs)
  expect(w.get('#au-verify').text()).toBe('AUDIT CHAIN BROKEN at #7')
  expect(w.find('#lg-events').exists()).toBe(false)
  expect(w.get('#au-table').text()).toContain('denied')
  expect(sent.some((s) => s.what.includes('/api/events'))).toBe(false)
})

it('drops the answer to an earlier search', async () => {
  let late: (r: Response) => void = () => {}
  const box = fakeBox(answers, ['logs.view'])
  w = await openPage(Logs)
  box.answers['GET /api/events?level=warn&q=&limit=300'] = () => new Promise((resolve) => { late = resolve })
  await w.get('#lg-level').setValue('warn')
  await w.get('#lg-level').setValue('info')
  await flushPromises()
  late(new Response(JSON.stringify([ev(9, 'warn', 'of the search before')])))
  await flushPromises()
  expect(rows()).toHaveLength(100)
})
