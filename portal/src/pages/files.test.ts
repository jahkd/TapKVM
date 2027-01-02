import { type VueWrapper, flushPromises } from '@vue/test-utils'
import { type MockInstance, afterEach, beforeEach, expect, it, vi } from 'vitest'
import * as files from '@/lib/files'
import { ApiError } from '@/lib/api'
import { toasts } from '@/lib/dialogs'
import { session } from '@/lib/session'
import { answerConfirm, fakeBox, openPage } from '@/test/box'
import Files from './files.vue'

const entry = (name: string, kind = 'file') => ({ name, kind, size: 5, mtime: 1, mode: '0644', owner: 'root' })
const answers = {
  'GET /api/files/list?path=%2F&offset=0&limit=100': { path: '/', entries: [entry('etc', 'dir'), entry('a.txt'), entry('x.bin')] },
  'GET /api/files/list?path=%2Fetc&offset=0&limit=100': { path: '/etc', entries: [] },
}
let w: VueWrapper
let upload: MockInstance<typeof files.upload>
beforeEach(() => { upload = vi.spyOn(files, 'upload').mockResolvedValue({}) })
afterEach(() => w.unmount())
async function open(perms = ['files.read', 'files.write']) {
  const box = fakeBox(answers, perms)
  session.elevatedUntil = Date.now() + 600_000
  w = await openPage(Files)
  return box
}
async function pick(...names: string[]) {
  const input = w.get('#fm-upload')
  Object.defineProperty(input.element, 'files', { value: names.map((n) => new File(['x'], n)), configurable: true })
  await input.trigger('change')
  await flushPromises()
}
const sentTo = () => upload.mock.calls.map((c) => c[0])

it('says how to go on after the question for the code was closed', async () => {
  const box = fakeBox({ 'GET /api/files/list?path=%2F&offset=0&limit=100': () => { throw new Error('cancelled') } }, ['files.read'])
  w = await openPage(Files)
  expect(w.get('#fm-table').text()).not.toContain('Loading')
  expect(w.get('#fm-table').text()).toContain('locked')
  box.answers['GET /api/files/list?path=%2F&offset=0&limit=100'] = answers['GET /api/files/list?path=%2F&offset=0&limit=100']
  await w.get('#fm-refresh').trigger('click')
  await flushPromises()
  expect(w.get('#fm-table').text()).toContain('a.txt')
})

it('opens a folder and goes up again', async () => {
  await open()
  await w.findAll('#fm-table tbody tr')[0]!.trigger('click')
  await flushPromises()
  expect(w.get('#fm-crumbs').text()).toContain('etc')
  expect(w.get('#fm-table').text()).toContain('This folder is empty.')
  await w.get('#fm-up').trigger('click')
  await flushPromises()
  expect(w.get('#fm-table').text()).toContain('a.txt')
})

it('asks before it overwrites, and sends the other files also after a no', async () => {
  await open()
  await pick('a.txt', 'new.txt')
  expect(sentTo()).toEqual([])
  await answerConfirm(false)
  expect(sentTo()).toEqual(['/api/files/upload?path=%2Fnew.txt&overwrite=false'])
})

it('goes on after a file that fails', async () => {
  await open()
  upload.mockRejectedValueOnce(new ApiError('disk full', 507))
  await pick('one', 'etc', 'two')
  expect(sentTo()).toHaveLength(2)
  expect(toasts.map((t) => t.text)).toEqual(expect.arrayContaining(['one: disk full', 'etc: /etc is a folder', 'Uploaded two']))
})

it('shows no change to an account that may only read', async () => {
  await open(['files.read'])
  expect(w.text()).toContain('Download')
  expect(w.text()).not.toMatch(/Rename|Delete|Upload…/)
})

it('shows the folder of the newest click, whichever answer comes last', async () => {
  let late: (r: Response) => void = () => {}
  const first = answers['GET /api/files/list?path=%2F&offset=0&limit=100']
  const two = { ...first, entries: [entry('slow', 'dir'), entry('etc', 'dir')] }
  fakeBox({ ...answers, 'GET /api/files/list?path=%2F&offset=0&limit=100': two, 'GET /api/files/list?path=%2Fslow&offset=0&limit=100': () => new Promise((resolve) => { late = resolve }) }, ['files.read'])
  w = await openPage(Files)
  const click = (name: string) => w.findAll('tbody tr').find((r) => r.text().includes(name))!.trigger('click')
  await click('slow')
  await click('etc')
  await flushPromises()
  late(new Response(JSON.stringify({ path: '/slow', entries: [entry('late.txt')] })))
  await flushPromises()
  expect(w.text()).not.toContain('late.txt')
})

it('asks the box for the next page of a big folder, and a new folder starts at its first page', async () => {
  const many = (from: number, n: number) => ({ path: '/', offset: from, total: 150, entries: [entry('etc', 'dir'), ...Array.from({ length: n - 1 }, (_, i) => entry(`f${from + i}`))] })
  const box = fakeBox({ ...answers, 'GET /api/files/list?path=%2F&offset=0&limit=100': many(0, 100), 'GET /api/files/list?path=%2F&offset=100&limit=100': many(100, 50) }, ['files.read'])
  w = await openPage(Files)
  expect(w.get('#fm-pages [role=status]').text()).toBe('1–100 of 150')
  await w.get('#fm-pages .page-next').trigger('click'); await flushPromises()
  expect(w.get('#fm-pages [role=status]').text()).toBe('101–150 of 150')
  expect(w.text()).toContain('f100')
  await w.get('#fm-refresh').trigger('click'); await flushPromises()
  expect(box.sent.at(-1)!.what).toBe('GET /api/files/list?path=%2F&offset=100&limit=100')
  await w.findAll('tbody tr').find((r) => r.text().includes('etc'))!.trigger('click'); await flushPromises()
  expect(box.sent.at(-1)!.what).toBe('GET /api/files/list?path=%2Fetc&offset=0&limit=100')
  expect(w.find('#fm-pages').exists()).toBe(false)
})
