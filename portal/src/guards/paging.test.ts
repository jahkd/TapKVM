import { expect, it } from 'vitest'

// D272: a list that can grow has pages. Each table row says which it is: it comes from a page
// (`…rows` of usePaging), or its list is here with the reason why it stays short.
const SHORT: Record<string, string> = {
  'cards/ConnectedCard.vue: r?.usb': 'the USB ports of the box',
  'cards/FirewallCard.vue: rules': '64 rules at most (firewall.rs)',
  'cards/HomeAssistantCard.vue: r?.logins': 'one login for each camera viewer that an admin made',
  'pages/clients.vue: groups': 'the groups that an admin made',
  'pages/compliance/fail2ban.vue: jails': 'the jails of fail2ban',
  'pages/compliance/lynis.vue: r?.history': '20 scans at most (netd_lynis.rs)',
  'pages/dashboard.vue: nets': 'the network interfaces of the box',
  'pages/dashboard.vue: disks': 'the disks of the box',
  'pages/system/automations.vue: rows': 'a fixed list',
  'pages/system/hardware.vue: memory': 'parts of the box',
  'pages/system/hardware.vue: nets': 'parts of the box',
  'pages/system/hardware.vue: disks': 'parts of the box',
  'pages/system/hardware.vue: pci': 'parts of the box',
  'pages/system/hardware.vue: usb': 'parts of the box',
  'pages/system/hardware.vue: video': 'parts of the box',
  'pages/system/hardware.vue: sound': 'parts of the box',
  'pages/system/hardware.vue: encoders': 'parts of the box',
  'pages/system/hardware.vue: power': 'parts of the box',
  'pages/system/hardware.vue: sensors': 'parts of the box',
  'pages/system/health.vue: items': 'a fixed list of checks',
  'pages/system/jobs.vue: rows': 'a fixed list',
  'pages/system/storage.vue: volumes': 'the drives of the box',
  'pages/system/storage.vue: shareList': '8 shares at most (shares.rs)',
  'components/DeviceStream.vue: rows': '12 rows at most',
  'components/RestoreDialog.vue: facts': 'a fixed list',
}
// The server sends one page of these (useServerPages).
const SERVER = ['pages/files.vue: entries', 'pages/system/storage.vue: files']
// Lists that are not table rows and can grow.
const GROWS: Record<string, string> = {
  'pages/logs.vue': 'lg-pages', 'pages/system/shell.vue': 'pkg-pages', 'components/BellDialog.vue': 'bell-pages',
}
const files = import.meta.glob<string>('../**/*.vue', { query: '?raw', import: 'default', eager: true })

it('each table has pages, or a reason why it stays short', () => {
  const open: string[] = [], used = new Set<string>()
  let paged = 0
  for (const [f, text] of Object.entries(files)) {
    for (const m of text.matchAll(/<tr v-for="[^"]+? in ([^"]+)"/g)) {
      const list = `${f.slice('../'.length)}: ${m[1]}`
      if (/^(?:\w+\.)?(?:pages|\w+Pages)\.rows$/.test(m[1]!)) paged++
      else if (SERVER.includes(list) && text.includes('useServerPages(')) paged++
      else if (SHORT[list]) used.add(list)
      else open.push(list)
    }
  }
  expect(open).toEqual([])
  expect(Object.keys(SHORT).filter((k) => !used.has(k)), 'lists that are gone').toEqual([])
  expect(paged).toBeGreaterThan(15)
})
it('each list with pages has its bar', () => {
  for (const [f, text] of Object.entries(files)) {
    const made = (text.match(/use(?:Paging(?:<any>)?|ServerPages)\(/g) ?? []).length
    const bars = (text.match(/<PageBar /g) ?? []).length
    // One function of the log page makes the pages of both of its lists.
    expect(bars, f).toBe(f.endsWith('/logs.vue') ? 2 : made)
  }
  for (const [f, id] of Object.entries(GROWS)) expect(files[`../${f}`], f).toContain(`<PageBar id="${id}"`)
})
it('no list is cut off without a word', () => {
  // `slice(0, 200)` hid the rest of the updates. A short preview of a few rows is no list.
  const cut = Object.entries(files).flatMap(([f, text]) => [...text.matchAll(/v-for="[^"]*\.slice\(0, (\d+)\)/g)].filter((m) => Number(m[1]) > 20).map(() => f))
  expect(cut).toEqual([])
})
