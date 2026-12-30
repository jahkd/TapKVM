import { beforeEach, expect, it } from 'vitest'
import Restarts from '@/pages/system/restarts.vue'
import { fakeBox, openPage } from '@/test/box'
import { tools, toolsError } from './tools'

beforeEach(() => { tools.value = null; toolsError.value = '' })
it('says why the box could not list its tools', async () => {
  fakeBox({ 'GET /api/tools': () => new Response('{"error":"the system helper is not running"}', { status: 503 }) }, ['system.manage', 'dashboard.view'])
  const w = await openPage(Restarts)
  expect(w.get('#nr-table').text()).toBe('Could not load this list: the system helper is not running')
  w.unmount()
})
