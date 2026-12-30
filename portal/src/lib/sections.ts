import { nextTick, onBeforeUnmount, onMounted } from 'vue'
import { useRoute, useRouter } from 'vue-router'

export interface CardBox { id: string; top: number; bottom: number }

/** The card a person reads now: the first one that goes on below the header. */
export function currentSection(cards: CardBox[], header: number, atEnd: boolean): string {
  if (!cards.length || cards[0]!.top > header) return ''
  if (atEnd) return cards.at(-1)!.id
  return cards.find((c) => c.bottom > header + 8)?.id ?? ''
}

const headerHeight = () => document.querySelector('.topbar')?.getBoundingClientRect().height ?? 0
const cardElements = () => [...document.querySelectorAll<HTMLElement>('main [data-section]')].filter((e) => e.getClientRects().length)

/** Bring the card `id` under the header. */
export function showSection(id: string): boolean {
  const el = cardElements().find((e) => e.dataset.section === id)
  if (!el) return false
  scrollTo({ top: el.getBoundingClientRect().top + scrollY - headerHeight() - 12 })
  return true
}

/** The address follows the card on the screen, and an address with a card opens at it. */
export function useSections() {
  const route = useRoute()
  const router = useRouter()
  let timer = 0
  let byPerson = false

  const follow = () => {
    // The page grows while its lists load: only a person's scrolling counts.
    if (!byPerson) return
    clearTimeout(timer)
    timer = window.setTimeout(() => {
      const boxes = cardElements().map((e) => {
        const r = e.getBoundingClientRect()
        return { id: e.dataset.section!, top: r.top, bottom: r.bottom }
      })
      const atEnd = scrollY > 0 && innerHeight + scrollY >= document.documentElement.scrollHeight - 2
      const id = currentSection(boxes, headerHeight(), atEnd)
      const hash = id ? `#${id}` : ''
      if (hash !== route.hash) void router.replace({ path: route.path, hash, state: { ...history.state, scrolled: true } })
    }, 120)
  }
  const person = () => { byPerson = true }
  const events = ['wheel', 'touchmove', 'keydown', 'pointerdown'] as const

  onMounted(() => {
    addEventListener('scroll', follow, { passive: true })
    events.forEach((e) => addEventListener(e, person, { passive: true }))
  })
  onBeforeUnmount(() => {
    clearTimeout(timer)
    removeEventListener('scroll', follow)
    events.forEach((e) => removeEventListener(e, person))
  })

  /** Open at `hash` and stay there while the cards above it load. */
  return async function open(hash: string) {
    byPerson = false
    await nextTick()
    if (!hash) { scrollTo(0, 0); return }
    const id = decodeURIComponent(hash.slice(1))
    for (let i = 0; i < 20 && !byPerson; i++) {
      showSection(id)
      await new Promise((r) => setTimeout(r, 100))
    }
  }
}
