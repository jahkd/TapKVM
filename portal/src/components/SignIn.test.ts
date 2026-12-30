import { flushPromises, mount } from '@vue/test-utils'
import { beforeEach, expect, it, vi } from 'vitest'
import { endSession, session } from '@/lib/session'
import SignIn from './SignIn.vue'

const fetchMock = vi.fn<typeof fetch>()
const answer = (status: number, body: unknown) => fetchMock.mockResolvedValueOnce(new Response(JSON.stringify(body), { status }))
beforeEach(() => {
  endSession()
  fetchMock.mockReset()
  vi.stubGlobal('fetch', fetchMock)
  // jsdom has no layout: a field counts as visible when it has a box.
  vi.spyOn(Element.prototype, 'getClientRects').mockReturnValue([{}] as unknown as DOMRectList)
  Element.prototype.scrollIntoView = vi.fn()
})
async function fill(w: ReturnType<typeof mount>) {
  await w.get('#lu').setValue(' sam ')
  await w.get('#lp').setValue('a password')
  await w.get('form').trigger('submit')
  await flushPromises()
}

it('sends nothing while a field is empty', async () => {
  const w = mount(SignIn, { attachTo: document.body })
  await w.get('form').trigger('submit')
  expect(fetchMock).not.toHaveBeenCalled()
  expect(w.get('#lu').attributes('aria-invalid')).toBe('true')
  w.unmount()
})

it('signs in with the name without spaces', async () => {
  answer(200, { csrf: 'c', role: 'admin', user: 'sam' })
  const w = mount(SignIn, { attachTo: document.body })
  await fill(w)
  expect(JSON.parse(fetchMock.mock.calls[0]![1]!.body as string)).toMatchObject({ username: 'sam', password: 'a password' })
  expect(session.signedIn).toBe(true)
  w.unmount()
})

it('asks for the code when the box wants one', async () => {
  answer(401, { error: 'Enter the code', code: 'totp_required' })
  const w = mount(SignIn, { attachTo: document.body })
  expect(w.find('#lt').exists()).toBe(false)
  await fill(w)
  expect(w.get('#lt').element).toBe(document.activeElement)
  expect(w.text()).toContain('Enter the code')
  answer(200, { csrf: 'c', role: 'admin', user: 'sam' })
  await w.get('#lt').setValue('123456')
  await w.get('form').trigger('submit')
  await flushPromises()
  expect(JSON.parse(fetchMock.mock.calls[1]![1]!.body as string).totp).toBe('123456')
  w.unmount()
})

it('says that a locked device key needs a recovery code', async () => {
  answer(401, { error: 'locked', code: 'device_key_locked' })
  const w = mount(SignIn, { attachTo: document.body })
  await fill(w)
  expect(w.get('#lt').attributes('placeholder')).toBe('recovery code')
  w.unmount()
})
