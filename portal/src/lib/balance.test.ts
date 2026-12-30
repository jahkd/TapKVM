import { expect, it } from 'vitest'
import { soloCards, spans } from './balance'

const W = true, c = false
it('widens a card that stays alone in its row', () => {
  expect(soloCards([c, c, c])).toEqual([false, false, true])
  expect(soloCards([c, W, c, c])).toEqual([true, false, false, false])
  expect(soloCards([W, W])).toEqual([false, false])
})
it('fills each row of the dashboard', () => {
  expect(spans([c, c, c, c], 3)).toEqual([1, 1, 1, 3])
  expect(spans([c, c, W, c], 3)).toEqual([1, 2, 1, 3])
  expect(spans([c, c, c], 3)).toEqual([1, 1, 1])
  expect(spans([c, c], 1)).toEqual([1, 1])
  expect(spans([], 3)).toEqual([])
})
