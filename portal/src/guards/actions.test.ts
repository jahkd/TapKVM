import { expect, it } from 'vitest'
import table from './permissions.json'
import { sources } from './templates'

interface Action { route: string; perm: string; server?: string }
const actions = table.actions as Action[]
/** An address without its query: a part that changes is "*". */
const plain = (route: string) => route.replace(/\$\{(?:[^{}]|\{[^}]*\})*\}/g, '*').replace(/\?.*$/, '').replace(/\*+/g, '*')
/** Does the address in a page fit the example address of the table? */
const fits = (page: string, example: string) => {
  const a = plain(page).split('/'), b = example.replace(/\?.*$/, '').split('/')
  return a.length === b.length && a.every((part, i) => part === b[i] || part === '*')
}
/** A request in lib/ is sent by the pages that import it. */
const senders = (file: string) => (file.startsWith('lib/')
  ? [file, ...Object.keys(sources).filter((f) => sources[f]!.includes(`'@/${file.replace(/\.ts$/, '')}'`))]
  : [file])
interface Call { file: string; route: string; at: number; src: string }
const calls: Call[] = Object.entries(sources).flatMap(([file, src]) =>
  [...src.matchAll(/(?<=["'`])\/api\/(?:\$\{(?:[^{}]|\{[^}]*\})*\}|[^"'`$])*/g)].map((m) => ({ file, route: m[0], at: m.index, src })))
/** The function around a request: from the last top-level line of the script before it. */
const before = ({ src, at }: Call) => { const s = src.slice(0, at); return s.slice(Math.max(...[...s.matchAll(/^(?:const|(?:export )?(?:async )?function|<)/gm)].map((m) => m.index), 0)) }

it('asks before a step that destroys something or locks a person out', () => {
  const destroys = (c: Call) => /\/(delete|remove|rollback|reboot|regenerate|recovery-codes|forget)$/.test(plain(c.route))
    || /^[^\n]*method: 'DELETE'/.test(c.src.slice(c.at))
    || (plain(c.route) === '/api/users/*' && /^[^\n]*(reset_password: true|disabled:)/.test(c.src.slice(c.at)))
  const found = calls.filter(destroys)
  expect(found.length).toBeGreaterThan(14)
  expect(found.filter((c) => !/confirmDialog\(|\bask\(|openDialog\(/.test(before(c))).map((c) => `${c.file}: ${c.route}`)).toEqual([])
})

it('asks for the code before a download that needs it', () => {
  const found = calls.filter((c) => table.elevated_downloads.some((r) => fits(c.route, r)) && /download\(["'`]$/.test(c.src.slice(0, c.at)))
  expect(found.length).toBeGreaterThan(3)
  expect(found.filter((c) => !before(c).includes('ensureElevated(')).map((c) => `${c.file}: ${c.route}`)).toEqual([])
})

it('asks for the permission that the server wants', () => {
  const bad: string[] = []
  for (const a of actions) {
    const route = a.route.slice(a.route.indexOf(' ') + 1)
    const files = calls.filter((c) => fits(c.route, route)).flatMap((c) => senders(c.file))
    if (!files.length) bad.push(`${a.route}: no page sends it`)
    // The page asks for it itself, or shows what the server says that the row needs.
    else if (!files.some((f) => sources[f]!.includes(`'${a.perm}'`) || (a.server && sources[f]!.includes(a.server)))) bad.push(`${a.route}: ${[...new Set(files)].join(', ')} without ${a.perm}`)
  }
  expect(bad).toEqual([])
})

it('never puts text into the page as HTML', () => {
  for (const [file, src] of Object.entries(sources)) expect(src.replace(/<!-- eslint-disable-next-line vue\/no-v-html -- a drawing from icons\.ts -->\s*<svg [^>]*v-html="icons\[p\.name\]"/g, ''), file).not.toMatch(/v-html|innerHTML = |outerHTML|insertAdjacentHTML|document\.write/)
})

it('stops each timer that starts again', () => {
  for (const [file, src] of Object.entries(sources)) {
    for (const m of src.matchAll(/(\w+(?:\.\w+)?) = (?:window\.)?set(Interval|Timeout)\(/g)) {
      const name = m[1]!.split('.').at(-1)!
      expect(src, `${file}: ${name}`).toMatch(new RegExp(`clear(Interval|Timeout)\\([\\w.]*${name}\\)`))
    }
    expect(src, `${file}: an interval without a name`).not.toMatch(/^\s*(window\.)?setInterval\(/m)
  }
})
