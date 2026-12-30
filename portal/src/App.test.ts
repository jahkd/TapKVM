import { flushPromises, mount } from '@vue/test-utils'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createMemoryHistory, createRouter } from 'vue-router'

const CODE = 'abcdefghij0123456789'
const session = { csrf: 'c', role: 'admin', user: 'ann', totp_enabled: true, elevated_minutes: 20 }
/** A new page load at `address`: the start-up code reads the address one time only. */
async function openApp(address: string, answers: Record<string, () => Response>, pageLoad = 0) {
  vi.resetModules()
  history.replaceState(null, '', address)
  const sent: { what: string; body: any }[] = []
  vi.stubGlobal('fetch', vi.fn<typeof fetch>(async (url, init) => {
    const what = `${init?.method ?? 'GET'} ${url}`
    sent.push({ what, body: init?.body ? JSON.parse(init.body as string) : undefined })
    return answers[what]?.() ?? new Response('{"error":"no"}', { status: 404 })
  }))
  const { default: App } = await import('./App.vue')
  // A page file comes over the network: with `pageLoad`, later than the first status.
  const component = pageLoad ? async () => { await new Promise((r) => setTimeout(r, pageLoad)); return { render: () => null } } : { render: () => null }
  // As in a browser: the address is there before the app starts, and the app itself opens it.
  const at = createMemoryHistory()
  at.replace('/system/jobs')
  const router = createRouter({ history: at, routes: [{ path: '/system/jobs', component }, { path: '/:any(.*)*', component: { render: () => null } }] })
  const w = mount(App, { global: { plugins: [router] } })
  const opened = router.isReady()
  if (!pageLoad) await opened
  await flushPromises()
  return { w, sent, router, opened }
}
const json = (v: unknown, status = 200) => () => new Response(JSON.stringify(v), { status })
beforeEach(() => { document.cookie = 'tapkvm_app=; max-age=0' })

describe('start of the page', () => {
  it('shows the sign-in without a session', async () => {
    const { w } = await openApp('/', { 'GET /api/session': json({ error: 'not signed in' }, 401) })
    expect(w.find('#login-form').exists()).toBe(true)
    expect(w.find('[role=alert]').exists()).toBe(false)
  })
  it('signs in with a one-time link and takes the code out of the address', async () => {
    const { w, sent } = await openApp(`/#login-code=${CODE}`, { 'POST /api/login/code': json(session), 'GET /api/status': json({ me: { perms: ['*'], build: {} }, server: { version: '1' } }) })
    expect(location.hash).toBe('')
    expect(sent[0]).toEqual({ what: 'POST /api/login/code', body: { code: CODE } })
    expect(w.find('#login-form').exists()).toBe(false)
    expect(w.text()).toContain('ann')
    w.unmount()
  })
  it('stays at the address when the page file comes after the first status', async () => {
    const { w, router, opened } = await openApp('/', { 'GET /api/session': json(session), 'GET /api/status': json({ me: { perms: ['dashboard.view', 'system.manage'], build: {} }, server: { version: '1' } }) }, 40)
    await opened
    await flushPromises()
    expect(router.currentRoute.value.path).toBe('/system/jobs')
    w.unmount()
  })
  it('says why a link does not work', async () => {
    const { w } = await openApp(`/#login-code=${CODE}`, { 'POST /api/login/code': json({ error: 'the code is too old' }, 401) })
    expect(w.get('[role=alert]').text()).toBe('Sign-in link: the code is too old')
    expect(location.hash).toBe('')
  })
  it('says on each System page that its actions run as root', async () => {
    const { w } = await openApp('/', { 'GET /api/session': json(session) })
    expect(w.text()).toContain('These actions run as root on the device.')
    w.unmount()
  })
})
