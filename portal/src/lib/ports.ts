import { api } from './api'
import { fieldError } from './forms.js'
import { portsClash } from './pure.js'

const KEYS = { camera: 'ha.rtsp_port', video: 'stream.plain_port' } as const
const other = {
  camera: async () => (await api('/api/stream/plain')).port,
  video: async () => (await api('/api/ha')).rtsp_port,
}
/** Says under the field `name` that another listener of the box uses the port. True when there is an error. */
export async function portClash(form: HTMLFormElement, name: string, what: keyof typeof KEYS, port: number): Promise<boolean> {
  // An account that cannot read the other setting gets the answer of the box.
  const used = await other[what]().catch(() => undefined)
  const c = portsClash({ [KEYS[what]]: port, [KEYS[what === 'camera' ? 'video' : 'camera']]: used }, [Number(location.port) || (location.protocol === 'https:' ? 443 : 80)])
  if (!c?.keys.includes(KEYS[what])) return false
  fieldError(form, name, c.message)
  return true
}
