import { computed, reactive, shallowRef, watch } from 'vue'

/** Rows that stay on the server until someone asks for them. */
export interface Older { ended: () => boolean; load: () => Promise<unknown> }

/**
 * One page of a long list (D272). The list stays whole in the browser, and the table shows `rows`.
 * A change of `key` (another folder, another filter) goes back to the first page.
 */
export function usePaging<T>(all: () => readonly T[] | null | undefined, { size = 50, key, older }: { size?: number; key?: () => unknown; older?: Older } = {}) {
  const wanted = shallowRef(0)
  const list = computed(() => all() ?? [])
  // After a list became shorter, the last page that still has rows.
  const start = computed(() => Math.min(wanted.value, Math.max(0, Math.ceil(list.value.length / size) - 1) * size + (wanted.value % size)))
  const total = computed(() => list.value.length)
  const more = computed(() => !!older && !older.ended())
  const end = computed(() => Math.min(start.value + size, total.value))
  const first = () => { wanted.value = 0 }
  async function next() {
    const from = start.value
    if (from + size >= total.value && more.value) await older!.load()
    if (from + size < total.value) wanted.value = from + size
  }
  const previous = () => { wanted.value = Math.max(0, start.value - size) }
  /** A new row came in front: a later page keeps showing the same rows. */
  const added = () => { if (wanted.value > 0) wanted.value++ }
  if (key) watch(key, first)
  return reactive({
    rows: computed(() => list.value.slice(start.value, end.value)), start, end, total, more,
    hasPrevious: computed(() => start.value > 0), hasNext: computed(() => end.value < total.value || more.value),
    first, next, previous, added,
  })
}
export type Paging = ReturnType<typeof usePaging<any>>

/**
 * A list with its pages on the server: each answer has the rows of one page, its `offset` and the
 * `total`. `query` goes into the address, and `load` gets the page that it names.
 */
export function useServerPages(answer: () => { offset?: number; total?: number } | undefined, load: () => Promise<unknown>, { size, rows }: { size: number; rows: () => number }) {
  const wanted = shallowRef(0)
  const start = computed(() => answer()?.offset ?? 0)
  const end = computed(() => start.value + rows())
  const total = computed(() => answer()?.total ?? end.value)
  async function go(to: number) {
    wanted.value = Math.max(0, to)
    try { await load() } finally { wanted.value = start.value } // no answer: the next load stays on this page
  }
  return reactive({
    start, end, total, more: false, query: computed(() => `offset=${wanted.value}&limit=${size}`),
    hasPrevious: computed(() => start.value > 0), hasNext: computed(() => start.value + size < total.value),
    first: () => { wanted.value = 0 }, next: () => go(start.value + size), previous: () => go(start.value - size),
  })
}
export type Pages = Pick<Paging, 'start' | 'end' | 'total' | 'more' | 'hasPrevious' | 'hasNext' | 'next' | 'previous'>
