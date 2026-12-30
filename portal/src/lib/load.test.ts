import { flushPromises, mount } from '@vue/test-utils'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { defineComponent, h } from 'vue'
import { ApiError } from './api'
import { useLoad } from './load'
import { endSession, session, startSession } from './session'
import { toasts } from './dialogs'

beforeEach(() => { vi.useFakeTimers(); endSession(); startSession(); session.perms = ['settings.view']; toasts.length = 0 })
afterEach(() => { vi.useRealTimers() })

function use<T>(get: (poll: boolean) => Promise<T>, opts = {}) {
  let r!: ReturnType<typeof useLoad<T>>
  const w = mount(defineComponent({ setup() { r = useLoad(get, opts); return () => h('i') } }))
  return { r, w }
}

it('goes from loading to ready', async () => {
  const { r } = use(async () => 5)
  expect(r.state.value).toBe('loading')
  await flushPromises()
  expect([r.state.value, r.data.value]).toEqual(['ready', 5])
})

it('does not ask the box for what the account may not see', async () => {
  const get = vi.fn<() => Promise<number>>(async () => 1)
  const { r } = use(get, { perm: 'ssh.manage' })
  await flushPromises()
  expect(r.state.value).toBe('denied')
  expect(get).not.toHaveBeenCalled()
})

it('says that the load failed, and keeps the old data when a later one fails', async () => {
  const get = vi.fn<() => Promise<number>>().mockRejectedValueOnce(new ApiError('no', 500)).mockResolvedValueOnce(2).mockRejectedValueOnce(new ApiError('no', 500))
  const { r } = use(get)
  await flushPromises()
  expect(r.state.value).toBe('failed')
  expect(toasts.length).toBe(1)
  await r.load()
  expect(r.state.value).toBe('ready')
  await r.load()
  expect([r.state.value, r.data.value]).toEqual(['ready', 2])
})

it('polls while the answer asks for it, quietly, and stops with the page', async () => {
  let n = 0
  const get = vi.fn<(poll: boolean) => Promise<number>>(async () => ++n)
  const { r, w } = use(get, { every: (v: number) => (v < 3 ? 1000 : null) })
  await flushPromises()
  await vi.advanceTimersByTimeAsync(5000)
  expect(r.data.value).toBe(3)
  expect(get.mock.calls.map((c) => c[0])).toEqual([false, true, true])
  n = 0
  await r.load()
  w.unmount()
  await vi.advanceTimersByTimeAsync(5000)
  expect(n).toBe(1)
})

it('drops an answer that is older than the one shown', async () => {
  let first!: (v: string) => void
  const get = vi.fn<() => Promise<string>>().mockReturnValueOnce(new Promise((r) => { first = r })).mockResolvedValueOnce('new')
  const { r } = use(get)
  await r.load()
  first('old')
  await flushPromises()
  expect(r.data.value).toBe('new')
})
