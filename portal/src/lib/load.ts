import { onScopeDispose, shallowRef } from 'vue'
import { guard, isQuiet } from './guard'
import { can, session } from './session'

/** `locked`: a person closed the question for the code. */
export type LoadState = 'loading' | 'ready' | 'failed' | 'denied' | 'locked'
interface Options<T> {
  /** Without this permission the page does not ask the box. */
  perm?: string
  /** The time until the next quiet load, or null for none. */
  every?: (data: T) => number | null
  /** Load when the page opens. */
  now?: boolean
}

/** One list or value of the box: its data, its state, and the poll that ends with the page. */
export function useLoad<T = any>(get: (poll: boolean) => Promise<T>, { perm, every, now = true }: Options<T> = {}) {
  const data = shallowRef<T>()
  const state = shallowRef<LoadState>('loading')
  let asked = 0
  let shown = 0
  let timer = 0
  let gone = false
  /** The last poll got no answer: the data are from before. */
  const stale = shallowRef(false)
  /** Why the last load failed. */
  const error = shallowRef('')

  function again() {
    clearTimeout(timer)
    const ms = data.value === undefined || gone ? null : every?.(data.value as T)
    // eslint-disable-next-line @typescript-eslint/no-use-before-define -- the load and its poll call each other
    if (ms) timer = window.setTimeout(() => { void run(true) }, ms)
  }
  async function fetchIt(poll: boolean) {
    if (perm && !can(perm)) { state.value = 'denied'; return }
    clearTimeout(timer)
    const seq = ++asked
    const era = session.era
    try {
      const v = await get(poll)
      if (gone || era !== session.era || seq < shown) return
      shown = seq
      data.value = v
      state.value = 'ready'
      stale.value = false
    } catch (e) {
      if (gone || era !== session.era) return
      stale.value = true
      if (data.value === undefined) {
        if (!isQuiet(e)) { state.value = 'failed'; error.value = (e as Error).message }
        else if ((e as Error).message === 'cancelled') state.value = 'locked'
      }
      if (!poll) throw e
    } finally {
      again()
    }
  }
  const run = guard(fetchIt)
  const load = () => run(false)
  onScopeDispose(() => { gone = true; clearTimeout(timer) })
  if (now) void load()
  /** Shows an answer that another request brought. */
  const show = (v: T) => { shown = ++asked; data.value = v; state.value = 'ready'; stale.value = false; again() }
  return { data, state, stale, error, load, show, refresh: () => run(true) }
}
