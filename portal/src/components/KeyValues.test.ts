import { mount } from '@vue/test-utils'
import { expect, it } from 'vitest'
import KeyValues from './KeyValues.vue'

// Rows are often `condition && value`: a condition that is not true hides the row.
it('hides a row without a value, and shows 0', () => {
  const w = mount(KeyValues, { props: { rows: [['Note', false], ['Next', null], ['Name', undefined], ['Viewers', 0], ['Mode', 'on']] } })
  expect(w.text()).not.toContain('false')
  for (const gone of ['Note', 'Next', 'Name']) expect(w.text()).not.toContain(gone)
  expect(w.text()).toContain('Viewers')
  expect(w.text()).toContain('0')
  expect(w.text()).toContain('Mode')
})
