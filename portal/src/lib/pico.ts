import { shallowRef } from 'vue'
import { BACKGROUND, api, post } from '@/lib/api'
import { toast } from '@/lib/dialogs'

export type PicoAction = 'check' | 'update' | 'newest' | 'bootsel'

/** One question or update at a time for the Pico on the serial wires. `after` loads the new state. */
export function usePico(after: () => Promise<unknown>) {
  const working = shallowRef<PicoAction | ''>('')
  const percent = shallowRef<number | null>(null)
  async function run(action: PicoAction) {
    working.value = action
    const sends = action === 'update' || action === 'newest'
    const poll = sends ? window.setInterval(async () => { try { percent.value = (await api('/api/kvm', BACKGROUND)).firmware?.percent ?? percent.value } catch { /* the next one */ } }, 1000) : 0
    try { toast((await post('/api/kvm/firmware', { action })).note) } finally {
      clearInterval(poll)
      working.value = ''
      percent.value = null
      await after()
    }
  }
  return { working, percent, run }
}

/** What an update does, for the question before it. */
export const PICO_UPDATE = 'The keyboard and mouse stop for about half a minute. The Pico stays plugged into the source, and keeps its old firmware if something goes wrong.'
