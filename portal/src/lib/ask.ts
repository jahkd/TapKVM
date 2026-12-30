import { type Component, markRaw, shallowRef } from 'vue'

interface Open { id: number; component: Component; props: Record<string, unknown>; done: (v: unknown) => void; cancel: () => void }
export const openDialogs = shallowRef<Open[]>([])
let last = 0

/** Opens `component` as a dialog. It answers with its `done` event. A close without an answer rejects with "cancelled". */
export function openDialog<T = void>(component: Component, props: Record<string, unknown> = {}): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const id = ++last
    const drop = () => { openDialogs.value = openDialogs.value.filter((d) => d.id !== id) }
    openDialogs.value = [...openDialogs.value, {
      id, component: markRaw(component), props,
      done: (v) => { drop(); resolve(v as T) },
      cancel: () => { drop(); reject(new Error('cancelled')) },
    }]
  })
}
export const closeDialogs = () => [...openDialogs.value].forEach((d) => d.cancel())
