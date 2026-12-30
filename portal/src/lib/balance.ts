import type { Directive } from 'vue'

/** The cards that stay alone in a row of a two-column page. A `wide` card has a row of its own. */
export function soloCards(wide: boolean[]): boolean[] {
  const solo = wide.map(() => false)
  let open = -1
  wide.forEach((w, i) => {
    if (w) { if (open >= 0) solo[open] = true; open = -1 } else open = open >= 0 ? -1 : i
  })
  if (open >= 0) solo[open] = true
  return solo
}
/** How many columns each card takes, so that no row of the dashboard ends early. */
export function spans(wide: boolean[], columns: number): number[] {
  const out = wide.map(() => 1)
  let used = 0
  const close = (i: number) => { if (used) out[i] = 1 + columns - used; used = 0 }
  wide.forEach((w, i) => {
    if (w) close(i - 1)
    else if (++used === columns) used = 0
  })
  close(wide.length - 1)
  return out
}

const isWide = (e: HTMLElement) => e.classList.contains('wide')
function balance(grid: HTMLElement) {
  const cards = ([...grid.children] as HTMLElement[]).filter((c) => c.classList.contains('card'))
  if (grid.classList.contains('grid-forms')) { soloCards(cards.map(isWide)).forEach((s, i) => cards[i]!.classList.toggle('solo', s)); return }
  cards.forEach((c) => { c.style.gridColumn = '' })
  const columns = getComputedStyle(grid).gridTemplateColumns.split(' ').filter(Boolean).length || 1
  spans(cards.map(isWide), columns).forEach((n, i) => { if (n > 1) cards[i]!.style.gridColumn = `span ${n}` })
}
const watchers = new WeakMap<HTMLElement, () => void>()
/** v-balance on a grid of cards: it fills each row, also when a card comes, goes or the window changes. */
export const vBalance: Directive<HTMLElement> = {
  mounted(grid) {
    const now = () => balance(grid)
    const cards = new MutationObserver(now)
    cards.observe(grid, { childList: true })
    addEventListener('resize', now)
    watchers.set(grid, () => { cards.disconnect(); removeEventListener('resize', now) })
    now()
  },
  updated: balance,
  beforeUnmount(grid) { watchers.get(grid)?.() },
}
