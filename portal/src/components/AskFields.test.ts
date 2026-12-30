import { flushPromises, mount } from '@vue/test-utils'
import { beforeEach, expect, it } from 'vitest'
import { closeDialogs } from '@/lib/ask'
import { ask } from '@/lib/ask-fields'
import { fakeBox } from '@/test/box'
import DialogHost from './DialogHost.vue'

beforeEach(() => { fakeBox({}, []); closeDialogs() })
const open = async (o: Parameters<typeof ask>[0]) => {
  const w = mount(DialogHost, { attachTo: document.body })
  const answer = ask(o)
  answer.catch(() => {})
  await flushPromises()
  return { w, answer }
}

it('returns the values only when each field is right', async () => {
  const { w, answer } = await open({ title: 'Load', fields: [{ name: 'module', label: 'Name', required: true, attrs: { 'pattern': '[a-z]+', 'data-rule': 'Letters only' } }, { name: 'persist', label: 'At boot', kind: 'check' }] })
  await w.get('input[name=module]').setValue('I2C!')
  await w.get('form').trigger('submit')
  expect(w.text()).toContain('Letters only')
  await w.get('input[name=module]').setValue('i')
  await w.get('input[name=persist]').setValue(true)
  await w.get('form').trigger('submit')
  await flushPromises()
  expect(await answer).toEqual({ module: 'i', persist: true })
  expect(w.find('dialog').exists()).toBe(false)
  w.unmount()
})

it('rejects when it closes, and shows a field only when it applies', async () => {
  const { w, answer } = await open({ title: 'Share', fields: [{ name: 'kind', label: 'Type', kind: 'select', value: 'smb', options: [['smb', 'SMB'], ['nfs', 'NFS']] }, { name: 'user', label: 'User', when: (v) => v.kind === 'smb' }] })
  expect(w.find('input[name=user]').exists()).toBe(true)
  await w.get('select').setValue('nfs')
  expect(w.find('input[name=user]').exists()).toBe(false)
  await w.get('dialog').trigger('close')
  await expect(answer).rejects.toThrow('cancelled')
  w.unmount()
})
