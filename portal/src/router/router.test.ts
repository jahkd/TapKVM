import { expect, it } from 'vitest'
import { pages } from '@/lib/pages'
import { routes } from '.'

it('has a page for each entry of the menu', () => {
  const built = routes.map((r) => r.path)
  const missing = pages.flatMap((p) => p.subs?.map((s) => `/${p.name}/${s.name}`) ?? [`/${p.name}`]).filter((p) => !built.includes(p))
  expect(missing).toEqual([])
})
