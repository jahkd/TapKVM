import { flushPromises } from '@vue/test-utils'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { fakeBox } from '@/test/box'
import { followTask, loadNotices, notices, scheduleNotices, stopNotices, unread } from './notices'
import { endSession } from './session'

const task = (state: string) => ({ unread: 1, items: [{ id: 5, kind: 'task', state, title: 't', step: 'half', progress: 50, actor: '', read: false }] })
beforeEach(() => { vi.useFakeTimers() })
afterEach(() => { stopNotices(); vi.useRealTimers() })

it('looks for news every 15 s, and not after the sign-out', async () => {
  const box = fakeBox({ 'GET /api/notices': { items: [], unread: 0 } }, [])
  scheduleNotices()
  await vi.advanceTimersByTimeAsync(31_000)
  expect(box.sent.length).toBe(2)
  // These requests do not keep an idle session open.
  expect(new Headers(vi.mocked(fetch).mock.calls[0]![1]!.headers).get('X-TapKVM-Background')).toBe('1')
  endSession()
  stopNotices()
  await vi.advanceTimersByTimeAsync(60_000)
  expect(box.sent.length).toBe(2)
})

it('gives the list of one account never to the next', async () => {
  let answer: (r: Response) => void = () => {}
  fakeBox({}, [])
  vi.stubGlobal('fetch', () => new Promise((resolve) => { answer = resolve }))
  const late = loadNotices()
  endSession()
  answer(new Response(JSON.stringify(task('running'))))
  await late
  expect([notices.value, unread.value]).toEqual([[], 0])
})

it('follows a task to its end', async () => {
  const box = fakeBox({ 'GET /api/notices': task('running') }, [])
  const steps: string[] = []
  const end = followTask(5, 'Turn on', (t) => steps.push(t))
  await vi.advanceTimersByTimeAsync(1600)
  expect(steps).toEqual(['half (50%)'])
  box.answers['GET /api/notices'] = task('ok')
  await vi.advanceTimersByTimeAsync(1600)
  expect((await end).state).toBe('ok')
})

it('stops to follow a task at the sign-out', async () => {
  const box = fakeBox({ 'GET /api/notices': task('running') }, [])
  const end = followTask(5).catch((e: Error) => e.message)
  await vi.advanceTimersByTimeAsync(1600)
  endSession()
  await vi.advanceTimersByTimeAsync(1600)
  expect(await end).toBe('cancelled')
  const n = box.sent.length
  stopNotices()
  await vi.advanceTimersByTimeAsync(60_000)
  await flushPromises()
  expect(box.sent.length).toBe(n)
})
