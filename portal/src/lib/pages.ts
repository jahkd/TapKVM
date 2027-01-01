import { TAB_PERMS, permAllows, tabShown } from './pure.js'

export interface SubPage { name: string; title: string; about: string; perm?: string }
export interface Page { name: string; title: string; subs?: SubPage[] }

/** The menu. Which account sees which page: TAB_PERMS in pure.js. */
export const pages: Page[] = [
  { name: 'dashboard', title: 'Dashboard' },
  { name: 'preview', title: 'Live preview' },
  { name: 'clients', title: 'Clients & users' },
  {
    name: 'system',
    title: 'System',
    subs: [
      { name: 'shell', title: 'Terminal & packages', about: 'A terminal on this device, its packages and kernel modules.' },
      { name: 'access', title: 'Linux users & SSH', about: 'Linux accounts, SSH keys and the SSH server.' },
      { name: 'storage', title: 'Storage & backup', about: 'Network shares, backups and recordings.' },
      { name: 'maintenance', title: 'Maintenance', about: 'Certificate, monitoring, updates, diagnostics and restart.' },
      { name: 'restarts', title: 'Restarts', about: 'Services still running libraries an update replaced, and whether a newer kernel waits for a restart (needrestart).' },
      { name: 'health', title: 'Health', about: 'Disks (SMART, eMMC wear, SD card errors), file systems and memory.' },
      { name: 'hardware', title: 'Hardware', about: 'What this device is made of: board, processor, network interfaces, storage, PCI and USB devices, sensors.' },
      { name: 'jobs', title: 'Jobs', about: 'Work that runs on a timer: schedules, last runs, history and Run now.' },
      { name: 'automations', title: 'Automations', about: 'What TapKVM does by itself when something happens, and where each one is set up.' },
    ],
  },
  { name: 'files', title: 'Files' },
  { name: 'logs', title: 'Logs & audit' },
  {
    name: 'compliance',
    title: 'Security checks',
    subs: [
      { name: 'soc2', title: 'SOC 2', about: 'The state of the security checks by SOC 2 criterion, with the evidence to download.' },
      { name: 'checks', title: 'Checks', about: 'What is set up safely on this device, and one-click fixes for what isn\'t.' },
      { name: 'lynis', title: 'Lynis', about: 'The Lynis security scanner: version, scans, reports and accepted risks.' },
      { name: 'fail2ban', title: 'Fail2ban', about: 'fail2ban: addresses banned after repeated failed SSH logins, and the limits.' },
    ],
  },
  {
    name: 'settings',
    title: 'Settings',
    subs: [
      { name: 'security', title: 'Security', about: 'Sign-in, the authenticator, session limits and stream encryption.' },
      { name: 'video', title: 'Video & audio', perm: 'settings.view', about: 'What the HDMI source is asked to send, picture quality and sound.' },
      { name: 'remote', title: 'Remote control', perm: 'settings.view', about: 'Control the HDMI source: keyboard and mouse, serial console, power and virtual media.' },
      { name: 'network', title: 'Network', perm: 'settings.view', about: 'Wi-Fi, the setup hotspot, the firewall and remote access.' },
      { name: 'integrations', title: 'Integrations', perm: 'settings.view', about: 'Alerts, log forwarding and Home Assistant.' },
      { name: 'device', title: 'Device', perm: 'settings.view', about: 'The clock, and what is kept in memory or written to disk.' },
    ],
  },
]

export const pageOf = (name: string) => pages.find((p) => p.name === name)
export const subsFor = (page: Page, perms: string[]) => (page.subs ?? []).filter((s) => !s.perm || permAllows(perms, s.perm))

function pathOf(page: Page, perms: string[], sub?: string): string {
  const subs = subsFor(page, perms)
  if (!subs.length) return `/${page.name}`
  return `/${page.name}/${(subs.find((s) => s.name === sub) ?? subs[0]!).name}`
}

export function firstAllowed(perms: string[]): string {
  const name = Object.keys(TAB_PERMS).find((t) => tabShown(t, perms)) ?? 'settings'
  return pathOf(pageOf(name)!, perms)
}

/** The path that `path` opens for an account with `perms`. */
export function resolvePage(path: string, perms: string[]): string {
  const [name = '', sub] = path.split('/').filter(Boolean)
  const page = pageOf(name)
  return page && tabShown(name, perms) ? pathOf(page, perms, sub) : firstAllowed(perms)
}

/** Links up to 1.6.1 had the page after a "#" (`/#system/jobs`). Null: not such a link. */
export function fromOldLink(path: string, hash: string): string | null {
  if (path !== '/') return null
  const [name = '', sub] = hash.slice(1).split('/')
  const page = pageOf(name)
  if (!page) return null
  return page.subs?.some((s) => s.name === sub) ? `/${name}/${sub}` : `/${name}`
}
