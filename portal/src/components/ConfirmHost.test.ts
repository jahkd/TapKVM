import { mount } from '@vue/test-utils'
import { nextTick } from 'vue'
import { expect, it } from 'vitest'
import { confirmDialog } from '@/lib/dialogs'
import ConfirmHost from './ConfirmHost.vue'

it('starts a dangerous question on Cancel and waits for the box', async () => {
  const w = mount(ConfirmHost, { attachTo: document.body })
  const p = confirmDialog('Delete the user?', { action: 'Delete user', danger: true, check: true })
  await nextTick(); await nextTick()
  const [cancel, ok] = w.findAll('button')
  expect(document.activeElement).toBe(cancel!.element)
  expect(ok!.attributes('disabled')).toBeDefined()
  await w.get('input').setValue(true)
  expect(ok!.attributes('disabled')).toBeUndefined()
  await w.get('form').trigger('submit')
  expect(await p).toBe(true)
  expect(w.find('dialog').exists()).toBe(false)
  w.unmount()
})

it('answers no when the dialog closes, as with Escape', async () => {
  const w = mount(ConfirmHost, { attachTo: document.body })
  const p = confirmDialog('Restart now?')
  await nextTick()
  await w.get('dialog').trigger('close')
  expect(await p).toBe(false)
  w.unmount()
})
