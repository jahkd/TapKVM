import { expect, it } from 'vitest'
import table from './permissions.json'
import { elements, sources } from './templates'

// Each part after a `<!--` starts with the comment.
const noComments = (html: string) => html.split('<!--').map((part, i) => (i ? part.split('-->').slice(1).join('-->') : part)).join('')
const plain = (html: string) => noComments(html).replace(/\{\{.*?\}\}/gs, 'X').replace(/<[^>]*>/g, ' ').replace(/&\w+;/g, 'x').replace(/\s+/g, ' ').trim()
const all = Object.entries(sources)
const find = (re: RegExp) => all.flatMap(([file, src]) => [...src.matchAll(re)].map((m) => ({ file, text: plain(m[1]!) })))

it('keeps each help line short: 160 characters, and 400 for the details', () => {
  const lines = find(/<HintText[^>]*>(.*?)<template #more>/gs)
  const details = find(/<template #more>(.*?)<\/template>/gs)
  const other = find(/<p [^>]*class="muted small[^>]*>((?:(?!<\/p>).)*)<\/p>/gs)
  expect(lines.length).toBeGreaterThan(30)
  expect(details.length).toBeGreaterThan(30)
  expect([...lines, ...other].filter((l) => l.text.length > 160)).toEqual([])
  expect(details.filter((d) => d.text.length > 400)).toEqual([])
  const seen = new Set<string>()
  expect(details.filter((d) => seen.has(d.text) || !seen.add(d.text)), 'the same details two times').toEqual([])
  // The details say something that the line does not.
  for (const { file, text } of details) {
    for (const l of lines.filter((x) => x.file === file)) {
      for (const s of l.text.split(/[.;:]/).map((x) => x.trim()).filter((x) => x.length > 25)) expect(text, `${file} repeats its help line`).not.toContain(s)
    }
  }
})

it('has only links that the keyboard reaches', () => {
  const links = elements.filter((e) => e.tag === 'a')
  expect(links.length).toBeGreaterThan(3)
  expect(links.filter((e) => !('href' in e.attrs)).map((e) => `${e.file}:${e.line}`)).toEqual([])
})

it('puts no button or link into another', () => {
  const inside = elements.filter((e) => ['button', 'a'].includes(e.tag) && e.parents.some((q) => ['button', 'a'].includes(q.tag)))
  expect(inside.map((e) => `${e.file}:${e.line}`)).toEqual([])
})

it('says to press Esc to leave the full screen, not to hold it', () => {
  for (const [file, src] of all) expect(src.toLowerCase(), file).not.toContain('hold esc')
})

it('uses no dialog of the browser', () => {
  for (const [file, src] of all) expect(src, file).not.toMatch(/(?<![\w.])(alert|confirm|prompt)\(|window\.(alert|confirm|prompt)\(/)
})

// The frame reads the status for every account: the box leaves out what an account may not see.
it('loads each System list only with the permission of its route', () => {
  const bad = table.loads.filter(({ get, perm }) => {
    // lib/jobs.ts follows a job that the person started.
    const users = all.filter(([file, src]) => file !== 'lib/jobs.ts' && (src.includes(`'${get}'`) || src.includes(`\`${get}?`)))
    return get !== '/api/status' && (!users.length || users.some(([, src]) => !src.includes(perm)))
  })
  expect(bad).toEqual([])
})

// A card is narrow or wide by itself: the window says nothing about it.
it('sets the columns of a card by the width of the card', () => {
  for (const [file, src] of all) expect(src, file).not.toMatch(/[\s"'](sm|md|lg|xl|2xl):grid-cols/)
})

// A box can start from an SD card, eMMC, SSD or NVMe disk. Other texts say "system disk".
it('says "SD card" only where SD cards are the subject', () => {
  const files = all.filter(([, src]) => /SD[\s-]cards?/.test(src)).map(([file]) => file).sort()
  expect(files).toEqual([
    'cards/StorageCard.vue', // the reason for fewer saves
    'lib/pages.ts', // Health: the errors of the card
    'lib/pure.js', // the kind of disk that the box found
    'pages/system/hardware.vue', // the list of disks
    'pages/system/health.vue', // the wear of the card
    'pages/system/storage.vue', // a recording wears the card
  ])
})
