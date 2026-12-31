import { type VueWrapper, flushPromises, mount } from '@vue/test-utils'
import { vi } from 'vitest'
import type { Component } from 'vue'
import { createMemoryHistory, createRouter } from 'vue-router'
import { vBalance } from '@/lib/balance'
import { confirmState } from '@/lib/dialogs'
import { endSession, session, startSession } from '@/lib/session'

type Answer = unknown | ((body: any) => unknown)
/** A box for the tests: `answers` has a key such as "GET /api/jobs". It keeps each request. */
export function fakeBox(answers: Record<string, Answer>, perms: string[]) {
  const sent: { what: string; body: any }[] = []
  endSession(); startSession()
  session.perms = perms
  vi.stubGlobal('fetch', vi.fn<typeof fetch>(async (url, init) => {
    const what = `${init?.method ?? 'GET'} ${url}`
    const body = init?.body ? JSON.parse(init.body as string) : undefined
    sent.push({ what, body })
    if (!(what in answers)) return new Response(JSON.stringify({ error: `no answer for ${what}` }), { status: 404 })
    const a = answers[what]
    let v = typeof a === 'function' ? a(body) : a
    if (v instanceof Promise) v = await v
    return v instanceof Response ? v : new Response(JSON.stringify(v))
  }))
  // jsdom has no layout: each field counts as visible.
  vi.spyOn(Element.prototype, 'getClientRects').mockReturnValue([{}] as unknown as DOMRectList)
  Element.prototype.scrollIntoView = vi.fn()
  return { sent, answers }
}
export async function openPage(page: Component): Promise<VueWrapper> {
  const router = createRouter({ history: createMemoryHistory(), routes: [{ path: '/:any(.*)*', component: { render: () => null } }] })
  const w = mount(page, { attachTo: document.body, global: { plugins: [router], directives: { balance: vBalance } } })
  await flushPromises()
  return w
}
export async function answerConfirm(yes: boolean) {
  await flushPromises()
  if (!confirmState.value) throw new Error('the page asked nothing')
  confirmState.value.answer(yes)
  await flushPromises()
}
