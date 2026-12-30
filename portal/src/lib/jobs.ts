import { api, post } from './api'
import { confirmDialog } from './dialogs'

export const SYSTEM_UPDATES = 'system_updates'

/** Runs a job and waits for its end. */
export async function runJob(id: string, secs = 600): Promise<any> {
  const find = async () => (await api('/api/jobs')).jobs.find((j: any) => j.id === id)
  const before = (await find())?.last
  await post(`/api/jobs/${encodeURIComponent(id)}/run`)
  for (let t = 0; t < secs; t += 3) {
    await new Promise((r) => setTimeout(r, 3000))
    const j = await find()
    if (j && !j.running && j.last !== before) return j
  }
  throw new Error('The job still runs. See System → Jobs.')
}
export const askRestart = () => confirmDialog('Restart the device now? Everyone watching or controlling it loses the connection until it is back, usually within two minutes.',
  { title: 'Restart the device', action: 'Restart', danger: true, check: true })
