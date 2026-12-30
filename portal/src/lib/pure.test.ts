import { expect, it } from 'vitest'
import { jobsPoll, permAllows } from './pure.js'

it('needs any one of the listed permissions', () => {
  expect(permAllows(['a'], 'a|b')).toBe(true)
  expect(permAllows(['c'], 'a|b')).toBe(false)
  expect(permAllows(undefined, 'a')).toBe(false)
  expect(permAllows(['a'], ''), 'no permission named').toBe(false)
})

it('looks slower at the long run of the system updates than at a short job', () => {
  const job = (id: string, running = false) => ({ id, running })
  expect(jobsPoll([job('a', true), job('system_updates', true)], false)).toBe(2500)
  expect(jobsPoll([job('a'), job('system_updates', true)], false)).toBe(10_000)
  expect(jobsPoll([job('a')], false)).toBeNull()
})
