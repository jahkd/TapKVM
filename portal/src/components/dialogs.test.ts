import { mount } from '@vue/test-utils'
import { expect, it, vi } from 'vitest'
import { fakeBox, openPage } from '@/test/box'
import { flushPromises } from '@vue/test-utils'
import PairingDialog from './PairingDialog.vue'
import RecoveryCodes from './RecoveryCodes.vue'
import SideMenu from './SideMenu.vue'

it('shows the recovery codes one time and offers them as a file', () => {
  fakeBox({}, [])
  URL.createObjectURL = vi.fn(() => 'blob:codes')
  URL.revokeObjectURL = vi.fn()
  const w = mount(RecoveryCodes, { props: { codes: ['aaaaa-bbbbb', 'ccccc-ddddd'] } })
  expect(w.get('pre').text()).toBe('aaaaa-bbbbb\nccccc-ddddd')
  expect(w.get('#rc-download').attributes()).toMatchObject({ href: 'blob:codes', download: expect.stringMatching(/^tapkvm-recovery-codes-.*\.txt$/) })
  w.unmount()
  expect(URL.revokeObjectURL).toHaveBeenCalledWith('blob:codes')
})

it('shows the pairing link as text to copy', () => {
  const uri = 'tapkvm://pair?host=a&code="<b>1'
  const w = mount(PairingDialog, { props: { pairing: { code: '123456', expires: 1, uri, qr_svg: '<svg xmlns="http://www.w3.org/2000/svg"></svg>' } } })
  expect(w.html()).not.toContain('<b>1')
  expect(w.text() + w.findAll('input').map((i) => i.element.value).join('')).toContain(uri)
  expect(w.findAll('button').map((b) => b.text())).toContain('Copy')
})

it('has the sign-out in the menu, where a phone shows it', async () => {
  fakeBox({}, [])
  const w = await openPage(SideMenu)
  await w.findAll('button').find((b) => b.text() === 'Sign out')!.trigger('click')
  await flushPromises()
  expect(w.emitted('signOut')).toHaveLength(1)
})
