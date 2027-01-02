import { expect, it, vi } from 'vitest'
import { effectScope, nextTick, shallowRef } from 'vue'
import { usePaging } from './paging'

const numbers = (n: number, from = 1) => Array.from({ length: n }, (_, i) => from + i)
const make = <T>(f: () => T): T => effectScope().run(f)!

it('shows a list page by page, and each row one time', async () => {
  const p = make(() => usePaging(() => numbers(120)))
  const seen = [...p.rows]
  expect([p.start, p.end, p.total, p.hasPrevious]).toEqual([0, 50, 120, false])
  while (p.hasNext) { await p.next(); seen.push(...p.rows) }
  expect(seen).toEqual(numbers(120))
  expect(p.rows).toEqual(numbers(20, 101))
  await p.next()
  expect(p.start).toBe(100)
  p.previous()
  expect(p.rows).toEqual(numbers(50, 51))
})
it('has no pages for a short list, and none for a list that is not there yet', () => {
  for (const all of [undefined, null, [], numbers(50)]) {
    const p = make(() => usePaging(() => all))
    expect([p.hasPrevious, p.hasNext, p.rows.length]).toEqual([false, false, all?.length ?? 0])
  }
})
it('stays on a page with rows when the list gets shorter', async () => {
  const all = shallowRef(numbers(101))
  const p = make(() => usePaging(() => all.value))
  await p.next(); await p.next()
  expect(p.rows).toEqual([101])
  all.value = numbers(100)
  expect(p.rows).toEqual(numbers(50, 51))
  all.value = []
  expect([p.start, p.rows.length, p.hasPrevious]).toEqual([0, 0, false])
})
it('goes to the first page for another folder or filter', async () => {
  const key = shallowRef('a')
  const p = make(() => usePaging(() => numbers(200), { key: () => key.value }))
  await p.next()
  key.value = 'b'
  await nextTick()
  expect(p.start).toBe(0)
})
it('asks the server for older rows only when a page needs them, and keeps the page if that fails', async () => {
  const all = shallowRef(numbers(20))
  let ended = false
  const load = vi.fn<() => Promise<void>>(async () => { all.value = [...all.value, ...numbers(5, 21)]; ended = true })
  const flag = shallowRef(0)
  const p = make(() => usePaging(() => all.value, { size: 10, older: { ended: () => (flag.value, ended), load: () => load().then(() => { flag.value++ }) } }))
  await p.next()
  expect([load.mock.calls.length, p.start, p.more]).toEqual([0, 10, true])
  load.mockRejectedValueOnce(new Error('no answer'))
  await expect(p.next()).rejects.toThrow('no answer')
  expect(p.start).toBe(10)
  await p.next()
  expect([p.rows, p.more, p.hasNext]).toEqual([numbers(5, 21), false, false])
})
it('keeps the rows of a later page when a new row comes in front', async () => {
  const all = shallowRef(numbers(30))
  const p = make(() => usePaging(() => all.value, { size: 10 }))
  const add = (n: number) => { all.value = [n, ...all.value]; p.added() }
  add(0)
  expect(p.rows[0]).toBe(0)
  await p.next()
  const before = [...p.rows]
  add(-1); add(-2)
  expect(p.rows).toEqual(before)
  p.previous(); p.previous()
  expect(p.rows[0]).toBe(-2)
})
