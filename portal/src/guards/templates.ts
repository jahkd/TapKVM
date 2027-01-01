import { type AttributeNode, type DirectiveNode, type ElementNode, type TemplateChildNode, parse as parseTemplate } from '@vue/compiler-dom'
import { CODE, NUMBER, PLAIN } from '@/lib/field'

/** Each source file of the portal except its tests: path from src/, and the text. */
export const sources: Record<string, string> = Object.fromEntries(
  Object.entries(import.meta.glob<string>('../**/*.{vue,ts,js}', { query: '?raw', import: 'default', eager: true }))
    .filter(([path]) => !path.endsWith('.test.ts') && !path.includes('/test/') && !path.startsWith('./'))
    .map(([path, text]) => [path.slice('../'.length), text]),
)

/** An element of a template. A bound attribute has its expression in braces: `{limits.min}`. */
export interface El {
  file: string
  line: number
  tag: string
  attrs: Record<string, string>
  parents: El[]
  /** The texts and expressions in the element. */
  text: string
  at: string
}
const SHARED: Record<string, Record<string, string>> = {
  PLAIN, NUMBER, CODE,
  FOLDER: PLAIN, // pages/system/storage.vue
  attrs: NUMBER, // cards/StorageCard.vue
}
function attrsOf(node: ElementNode): Record<string, string> {
  const out: Record<string, string> = {}
  for (const p of node.props as (AttributeNode | DirectiveNode)[]) {
    if (p.type === 6) out[p.name] = [out[p.name], p.value?.content ?? ''].filter(Boolean).join(' ')
    else if (p.name === 'bind') {
      const expr = p.exp?.loc.source ?? ''
      // `class` and `:class` of one element add up.
      if (p.arg) out[p.arg.loc.source] = [p.arg.loc.source === 'class' ? out.class : '', `{${expr}}`].filter(Boolean).join(' ')
      else {
        out['v-bind'] = expr
        for (const [name, shared] of Object.entries(SHARED)) if (new RegExp(`\\b${name}\\b`).test(expr)) Object.assign(out, shared)
      }
    } else out[`v-${p.name}`] = p.exp?.loc.source ?? ''
  }
  return out
}
function walk(file: string, nodes: TemplateChildNode[], parents: El[], out: El[]): string {
  let text = ''
  for (const n of nodes) {
    if (n.type === 2) text += n.content
    else if (n.type === 5) text += `{${n.content.loc.source}}`
    else if (n.type === 1) {
      const attrs = attrsOf(n)
      const el: El = { file, line: n.loc.start.line, tag: n.tag, attrs, parents, text: '', at: `${file}:${n.loc.start.line} <${n.tag} ${attrs.id ?? attrs.name ?? ''}>` }
      out.push(el)
      el.text = walk(file, n.children, [...parents, el], out)
      text += el.text
    }
  }
  return text
}
export const elements: El[] = Object.entries(sources).filter(([f]) => f.endsWith('.vue')).flatMap(([file, src]) => {
  const out: El[] = []
  walk(file, parseTemplate(src).children.filter((n) => n.type === 1 && n.tag === 'template'), [], out)
  return out
})

/** The type of a control. A password field with a "Show" box is a password field. */
export const kindOf = (e: El) => (e.tag !== 'input' ? e.tag : e.attrs.type?.includes("'password'") ? 'password' : e.attrs.type ?? 'text')
export const controls = elements.filter((e) => ['input', 'select', 'textarea'].includes(e.tag))
export const FORMS = ['PageForm', 'AskDialog', 'form']
export const formOf = (e: El) => e.parents.filter((p) => FORMS.includes(p.tag)).at(-1)
export const inside = (outer: El) => elements.filter((e) => e.parents.includes(outer))
