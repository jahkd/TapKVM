import { readFileSync } from 'node:fs'
import { expect, it } from 'vitest'
import { type El, elements } from './templates'

/** The style sheet and the templates must fit: a rule for a link does nothing for a button. */
const css = readFileSync('src/styles/app.css', 'utf8').replace(/\/\*[\s\S]*?\*\//g, '')
const tagOf = (el: El) => (el.tag === 'RouterLink' ? 'a' : el.tag)
/** Also the names in a binding such as `{ active: … }` or `active-class`, and a name with a part that changes: `pic-${scale}`. */
const has = (el: El, name: string) => {
  const own = `${el.attrs.class ?? ''} ${el.attrs['active-class'] ?? ''}`
  return new RegExp(`(?<![\\w-])${name}(?![\\w-])`).test(own) || [...own.matchAll(/([\w-]+-)\$\{/g)].some((m) => name.startsWith(m[1]!))
}
const partsOfFile = (component: string) => elements.filter((e) => e.file.endsWith(`/${component}.vue`))
/** What is around an element: in its file, and in each component that it is a part of. */
const around = (el: El) => el.parents.flatMap((e) => [e, ...(/^[A-Z]/.test(e.tag) ? partsOfFile(e.tag) : [])])

interface Part { tags: string[]; classes: string[] }
const partsOf = (rule: string): Part[] => rule.replace(/:has\([^)]*\)|::?[\w-]+(\([^)]*\))?|\[[^\]]*\]/g, '').split(/[\s>+~]+/).filter(Boolean)
  .map((p) => ({ tags: p.replace(/\..*$/, '').split('|').filter(Boolean), classes: [...p.matchAll(/\.([\w-]+)/g)].map((m) => m[1]!) }))
const rules = [...css.matchAll(/([^{};@]+)\{/g)]
  .flatMap((m) => m[1]!.replace(/:is\(([^)]*)\)/g, (_, list: string) => list.replace(/\s*,\s*/g, '|')).split(','))
  .map((s) => s.trim()).filter((s) => s.startsWith('.')).map((rule) => ({ rule, parts: partsOf(rule) }))
const fits = (el: El, p: Part, tag = p.tags[0]) => (!tag || tagOf(el) === tag) && p.classes.every((c) => has(el, c))
const isInside = (el: El, outer: Part[]) => outer.every((p) => around(el).some((a) => fits(a, p)))

it('has an element for each rule about a tag inside a class', () => {
  const cases = rules.filter((r) => r.parts.length > 1).flatMap(({ rule, parts }) => parts.at(-1)!.tags.map((tag) => ({ rule, parts, tag })))
  expect(cases.length).toBeGreaterThan(30)
  const dead = cases.filter(({ parts, tag }) => !elements.some((el) => fits(el, parts.at(-1)!, tag) && isInside(el, parts.slice(0, -1))))
  expect(dead.map(({ rule, tag }) => `${rule} (${tag})`)).toEqual([])
})

it('gives each button a look', () => {
  const styled = rules.filter((r) => r.parts.length === 1).flatMap((r) => r.parts[0]!.classes)
  const inside = rules.filter((r) => r.parts.length > 1 && r.parts.at(-1)!.tags.includes('button') && !r.parts.at(-1)!.classes.length)
  const buttons = elements.filter((el) => el.tag === 'button')
  expect(buttons.length).toBeGreaterThan(100)
  expect(buttons.filter((el) => !styled.some((c) => has(el, c)) && !inside.some((r) => isInside(el, r.parts.slice(0, -1)))).map((el) => el.at)).toEqual([])
})
