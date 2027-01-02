import { flushPromises, mount } from '@vue/test-utils'
import { expect, it } from 'vitest'
import { defineComponent, h } from 'vue'
import { usePaging } from '@/lib/paging'
import BannedList from './BannedList.vue'
import PageBar from './PageBar.vue'

const numbers = (n: number) => Array.from({ length: n }, (_, i) => i + 1)
const list = (n: number) => mount(defineComponent(() => {
  const p = usePaging(() => numbers(n))
  return () => h('div', [h('ul', { class: 'list' }, p.rows.map((x) => h('li', x))), h(PageBar, { p })])
}), { attachTo: document.body })

it('shows nothing for a short list', () => {
  expect(list(50).find('nav').exists()).toBe(false)
})
it('goes through a long list, and each page starts at its first row', async () => {
  const w = list(101)
  expect(w.get('[role=status]').text()).toBe('1–50 of 101')
  const [back, next] = w.findAll('button')
  expect([back!.attributes('disabled'), next!.attributes('disabled')]).toEqual(['', undefined])
  w.get('.list').element.scrollTop = 300
  await next!.trigger('click'); await flushPromises()
  expect(w.get('.list').element.scrollTop).toBe(0)
  expect(w.get('li').text()).toBe('51')
  await next!.trigger('click'); await flushPromises()
  expect(w.get('[role=status]').text()).toBe('101–101 of 101')
  expect(next!.attributes('disabled')).toBe('')
  await back!.trigger('click'); await flushPromises()
  expect(w.get('li').text()).toBe('51')
})
it('unbans an address of the second page', async () => {
  const w = mount(BannedList, { props: { manage: true, banned: numbers(25).map((n) => `192.0.2.${n}`) } })
  await w.get('.page-next').trigger('click'); await flushPromises()
  await w.findAll('button').find((b) => b.text() === 'Unban')!.trigger('click')
  expect(w.emitted('unban')).toEqual([['192.0.2.21']])
  expect(mount(BannedList, { props: { manage: false } }).text()).toBe('–')
})
