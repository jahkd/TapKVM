import { mount } from '@vue/test-utils'
import { expect, it } from 'vitest'
import { h } from 'vue'
import DataTable from './DataTable.vue'

const heads = ['Name', 'State', '']
const row = () => h('tr', [h('td', 'eth0'), h('td', 'up'), h('td', { class: 'actions' })])

it('gives each cell the name of its column, for the card view on a phone', () => {
  const w = mount(DataTable, { props: { heads, count: 1 }, slots: { default: row } })
  expect(w.findAll('td').map((c) => c.attributes('data-label'))).toEqual(['Name', 'State', ''])
})

it.each([['loading', 'Loading…'], ['failed', 'Could not load'], ['denied', 'permissions'], ['ready', 'Nothing yet.']] as const)('says why it is empty: %s', (state, text) => {
  const w = mount(DataTable, { props: { heads, count: 0, state, empty: 'Nothing yet.' } })
  expect(w.text()).toContain(text)
  expect(w.find('th').exists()).toBe(false)
})
