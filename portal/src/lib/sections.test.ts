import { expect, it } from 'vitest'
import { currentSection } from './sections'

const cards = [{ id: 'jobs', top: -300, bottom: 40 }, { id: 'updates', top: 60, bottom: 500 }, { id: 'log', top: 520, bottom: 900 }]

it('names the card under the header', () => expect(currentSection(cards, 56, false)).toBe('updates'))
it('names no card at the top of the page', () => {
  expect(currentSection(cards.map((c) => ({ ...c, top: c.top + 400, bottom: c.bottom + 400 })), 56, false)).toBe('')
})
it('names the last card at the end of the page', () => expect(currentSection(cards, 56, true)).toBe('log'))
it('works on a page without cards', () => expect(currentSection([], 56, true)).toBe(''))
