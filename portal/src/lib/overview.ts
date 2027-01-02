/** The words of the overview cards on the dashboard (D273). Each takes the answer of its route. */
export type Chip = [text: string, tone: '' | 'ok' | 'warn' | 'err']
export type Rows = [string, unknown][]
type When = (seconds: number) => string

const jobOf = (jobs: any[], id: string) => jobs.find((j) => j.id === id)
const lastOf = (j: any, when: When) => (j?.last ? when(j.last) : 'never')
/** A job that is off, or that never ran, did not fail. */
const failed = (j: any) => j.ok === false && !!j.last && j.schedule !== 'off'

export function jobsCard(jobs: any[], now: number, when: When): { chip: Chip; rows: Rows; failed: any[] } {
  const bad = jobs.filter(failed), busy = jobs.filter((j) => j.running)
  const next = jobs.filter((j) => j.next > now).sort((a, b) => a.next - b.next)[0]
  return {
    chip: bad.length ? [`${bad.length} failed`, 'err'] : busy.length ? [`${busy.length} running`, 'warn'] : ['all OK', 'ok'],
    rows: [['Running now', busy.map((j) => j.title).join(', ')], ['Next', next && `${next.title}, ${when(next.next)}`]],
    failed: bad.slice(0, 3),
  }
}

export function updatesCard(jobs: any[], version: string | undefined, when: When): { chip: Chip; rows: Rows } {
  const own = jobOf(jobs, 'update_check'), system = jobOf(jobs, 'packages')
  const waits = [own, system].some((j) => j?.ok && /\bavailable\b|\bis out\b/.test(j.result ?? ''))
  const known = [own, system].some((j) => j?.last)
  return {
    chip: [own, system].some((j) => j && failed(j)) ? ['check failed', 'warn'] : !known ? ['not checked', ''] : waits ? ['available', 'warn'] : ['up to date', 'ok'],
    rows: [['TapKVM', version], ['Newest release', own?.result], ['System packages', system?.result], ['Checked', lastOf(system, when)]],
  }
}

export function backupCard(job: any, when: When): { chip: Chip; rows: Rows } | null {
  if (!job) return null
  const off = !job.schedule || job.schedule === 'off'
  return {
    chip: failed(job) ? ['failed', 'err'] : off ? ['no schedule', 'warn'] : ['scheduled', 'ok'],
    rows: [['Schedule', off ? 'off' : job.schedule], ['Last', lastOf(job, when)], ['Result', job.result], ['Next', !off && job.next && when(job.next)]],
  }
}

export function accessCard(fw: any, tunnel: any): { chip: Chip; rows: Rows } | null {
  if (!fw && !tunnel) return null
  const foreign: string[] = (tunnel?.enabled && tunnel.helper?.foreign_routes) || []
  const gone = !!tunnel?.enabled && !!tunnel.helper && !tunnel.helper.connected
  const broken = !!fw?.enabled && fw.active === false
  const chip: Chip = foreign.length ? ['unknown route', 'err'] : broken ? ['firewall not in force', 'err'] : fw && !fw.enabled ? ['firewall off', 'warn'] : gone ? ['tunnel not connected', 'warn'] : ['protected', 'ok']
  return {
    chip,
    rows: [
      ['Firewall', fw && (broken ? 'on, but its rules are not in force' : fw.enabled ? `on, ${(fw.auto?.length ?? 0) + (fw.custom?.length ?? 0) + (fw.ssh_port ? 1 : 0)} open ports` : 'off')],
      ['Remote access', tunnel && (!tunnel.enabled ? 'off' : gone ? 'on, not connected' : 'on, connected')], ['Internet name', tunnel?.enabled && tunnel.host],
      ['Unknown route', foreign.join(', ')],
    ],
  }
}

const HEALTH: Record<string, Chip> = { ok: ['healthy', 'ok'], unknown: ['partly unknown', ''], warn: ['warning', 'warn'], fail: ['failing', 'err'] }
export function healthCard(h: any, when: When): { chip: Chip; rows: Rows } {
  const items: any[] = h.items ?? []
  return {
    chip: HEALTH[h.worst] ?? ['not checked', ''],
    rows: [['Checks', items.length ? `${items.filter((i) => i.status === 'ok').length} of ${items.length} OK` : null], ...items.filter((i) => i.status === 'warn' || i.status === 'fail').slice(0, 3).map((i) => [i.title, HEALTH[i.status]![0]] as [string, unknown]), ['Checked', h.checked ? when(h.checked) : 'never']],
  }
}

export function controlCard(k: any): { chip: Chip; rows: Rows } {
  const pico = k.firmware?.pico
  return {
    chip: !k.enabled ? ['off', ''] : !k.available ? ['not ready', 'warn'] : k.controller ? ['in use', 'ok'] : ['ready', 'ok'],
    rows: [
      ['Connected with', k.enabled && (k.adapters?.find((a: any) => a.id === k.adapter)?.label ?? k.adapter)], ['In control', k.controller && `${k.controller.user} (${k.controller.ip})`],
      ['Note', k.enabled && !k.available && k.note], ['Mouse type', k.enabled && k.mouse_mode], ['Firmware', pico && `${pico.version ?? 'none'}${pico.current ? '' : ` (${pico.packaged} is ready)`}`],
    ],
  }
}
