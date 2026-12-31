import { flushPromises } from '@vue/test-utils'
import { afterEach, expect, it, vi } from 'vitest'
import { fakeBox, openPage } from '@/test/box'
import SetupPage from './SetupPage.vue'

const STATE = { server_name: 'office', mode: 'hotspot', networks: [{ ssid: '<b>Home</b>', signal: 80, security: 'WPA2' }] }
afterEach(() => vi.useRealTimers())

async function join(answers: Record<string, unknown>) {
  const box = fakeBox({ 'GET /api/setup/status': STATE, 'POST /api/setup/connect': {}, ...answers }, [])
  const w = await openPage(SetupPage)
  await w.get('.net').trigger('click')
  await w.get('#pw').setValue('a password')
  await w.get('form').trigger('submit')
  await flushPromises()
  return { ...box, w }
}

it('shows the networks as text and joins the chosen one', async () => {
  const { sent, w } = await join({})
  expect(w.get('.ssid').text()).toBe('<b>Home</b>')
  expect(w.get('#srv').text()).toContain('"office"')
  expect(sent.at(-1)).toEqual({ what: 'POST /api/setup/connect', body: { ssid: '<b>Home</b>', password: 'a password' } })
  expect(w.get('#done').text()).toContain('https://office.local')
  w.unmount()
})

it('sends nothing for a password that is too short', async () => {
  const { sent } = fakeBox({ 'GET /api/setup/status': STATE }, [])
  const w = await openPage(SetupPage)
  await w.get('#manual').trigger('click')
  await w.get('#ssid').setValue('Other')
  await w.get('#pw').setValue('short')
  await w.get('form').trigger('submit')
  await flushPromises()
  expect(sent.map((s) => s.what)).toEqual(['GET /api/setup/status'])
  expect(w.get('#pw').attributes('aria-invalid')).toBe('true')
  w.unmount()
})

it('starts no timer for an answer that comes after the page is gone', async () => {
  vi.useFakeTimers()
  let answer: (state: unknown) => void = () => {}
  let late = false
  const { w } = await join({ 'GET /api/setup/status': () => (late ? new Promise((r) => { answer = r }) : STATE) })
  late = true
  await vi.advanceTimersByTimeAsync(5000)
  w.unmount()
  answer(STATE)
  await vi.advanceTimersByTimeAsync(0)
  await flushPromises()
  expect(vi.getTimerCount()).toBe(0)
})

it('shows the form again with the reason when the join fails', async () => {
  vi.useFakeTimers()
  let state: any = STATE
  const { w } = await join({ 'GET /api/setup/status': () => state })
  // An error from before this join is not the result of it.
  state = { ...STATE, last_error: 'old error' }
  await vi.advanceTimersByTimeAsync(5000)
  expect(w.find('dialog').exists()).toBe(false)
  state = { ...STATE, connecting: true }
  await vi.advanceTimersByTimeAsync(5000)
  state = { ...STATE, last_error: 'wrong password' }
  await vi.advanceTimersByTimeAsync(5000)
  expect(w.get('dialog').text()).toContain('wrong password')
  expect(w.find('#done').exists()).toBe(false)
  expect((w.get('#ssid').element as HTMLInputElement).value).toBe('<b>Home</b>')
  w.unmount()
  expect(vi.getTimerCount()).toBe(0)
})

it('says what to do when the scan gives no answer', async () => {
  fakeBox({ 'GET /api/setup/status': { ...STATE, networks: [] } }, [])
  const w = await openPage(SetupPage)
  expect(w.get('#nets').text()).toBe('No networks found. Try Rescan.')
  await w.get('#rescan').trigger('click')
  await flushPromises()
  expect(w.get('#nets').text()).toContain('Join the hotspot again')
  expect(w.get('#rescan').attributes('disabled')).toBeUndefined()
  w.unmount()
})
