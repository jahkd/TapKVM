import { mount } from '@vue/test-utils'
import { expect, it } from 'vitest'
import { status } from '@/lib/status'
import { fakeBox } from '@/test/box'
import RestartNote from './RestartNote.vue'

const comes = (more = {}) => { status.value = { restart_notice: { seconds: 299, reason: 'a new kernel is installed', can_postpone: true, ...more } } }

it('counts down to a restart, and postpones it', async () => {
  const box = fakeBox({ 'POST /api/jobs/system_updates/postpone': { after: 99 } }, ['kvm.control'])
  comes()
  const w = mount(RestartNote)
  expect(w.text()).toContain('a new kernel is installed')
  expect(w.text()).toContain('4:59')
  await w.get('#rn-hour').trigger('click')
  expect(box.sent[0]).toEqual({ what: 'POST /api/jobs/system_updates/postpone', body: { until: 'hour' } })
})

it('offers only what the account and the box allow', async () => {
  fakeBox({}, [])
  comes()
  expect(mount(RestartNote).findAll('button')).toEqual([])
  fakeBox({}, ['kvm.control'])
  comes({ can_postpone: false })
  expect(mount(RestartNote).findAll('button').map((b) => b.attributes('id'))).toEqual(['rn-window'])
  status.value = { restart_notice: null }
  expect(mount(RestartNote).find('#restart-note').exists()).toBe(false)
})
