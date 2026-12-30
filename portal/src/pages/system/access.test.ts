import { type VueWrapper, flushPromises } from '@vue/test-utils'
import { afterEach, expect, it } from 'vitest'
import { session } from '@/lib/session'
import { answerConfirm, fakeBox, openPage } from '@/test/box'
import Access from './access.vue'

const user = (name: string) => ({ name, uid: 1000, keys: 1, groups: [], sudo: false, locked: false, shell: '/bin/bash', deletable: true })
const box = () => {
  const b = fakeBox({ 'GET /api/ssh/users': { users: [user('ann'), user('bob')] }, 'GET /api/ssh/keys?user=bob': { keys: [{ fingerprint: 'SHA256:x', type: 'ed25519', comment: 'laptop <b>' }] }, 'POST /api/ssh/keys/delete': {} }, ['ssh.manage'])
  session.elevatedUntil = Date.now() + 600_000
  return b
}
let w: VueWrapper
afterEach(() => { w.unmount(); session.elevatedUntil = 0 })

it('does not ask for the code when it opens, and offers to unlock', async () => {
  const b = fakeBox({}, ['ssh.manage'])
  session.elevatedUntil = 0
  w = await openPage(Access)
  expect(b.sent).toEqual([])
  expect(w.findAll('button').map((x) => x.text()).join()).toMatch(/Unlock/)
})

it('opens the keys of an account from its row, and removes a key after a question', async () => {
  const b = box()
  w = await openPage(Access)
  await w.findAll('tbody tr').find((r) => r.text().includes('bob'))!.trigger('click')
  await flushPromises()
  expect(w.text()).toContain('laptop <b>')
  const remove = w.findAll('button').filter((x) => x.text() === 'Remove').at(-1)!
  await remove.trigger('click')
  await answerConfirm(false)
  expect(b.sent.map((s) => s.what)).not.toContain('POST /api/ssh/keys/delete')
  await remove.trigger('click')
  await answerConfirm(true)
  expect(b.sent.find((s) => s.what === 'POST /api/ssh/keys/delete')?.body).toEqual({ user: 'bob', fingerprint: 'SHA256:x' })
})
