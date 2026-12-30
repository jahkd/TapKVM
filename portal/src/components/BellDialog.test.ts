import { flushPromises } from '@vue/test-utils'
import { afterEach, expect, it } from 'vitest'
import { loadNotices, stopNotices } from '@/lib/notices'
import { fakeBox, openPage } from '@/test/box'
import BellDialog from './BellDialog.vue'

const items = [
  { id: 1, kind: 'task', state: 'running', title: 'Remote access <b>', step: 'Downloading', progress: 25, actor: 'ann', read: false, updated: 1 },
  { id: 2, kind: 'alert', state: 'warn', title: 'Storage nearly full', result: '', count: 3, read: true, updated: 1, link: '#system/storage' },
]
afterEach(stopNotices)

it('shows tasks and alerts, marks them as read, and clears only what ended', async () => {
  const box = fakeBox({ 'GET /api/notices': { items, unread: 1 }, 'POST /api/notices/read': {}, 'POST /api/notices/dismiss': {} }, [])
  await loadNotices()
  const w = await openPage(BellDialog)
  expect(w.text()).toContain('Remote access <b>')
  expect(w.get('progress').attributes('value')).toBe('25')
  expect(w.text()).toContain('3 times')
  expect(w.get('a').attributes('href')).toBe('/system/storage')
  expect(box.sent.find((s) => s.what === 'POST /api/notices/read')?.body).toEqual({ ids: [1] })
  await w.get('#bell-clear').trigger('click')
  await flushPromises()
  expect(box.sent.find((s) => s.what === 'POST /api/notices/dismiss')?.body).toEqual({ ids: [2] })
  w.unmount()
})
