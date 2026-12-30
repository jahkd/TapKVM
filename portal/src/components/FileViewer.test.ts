import { flushPromises, mount } from '@vue/test-utils'
import { expect, it, vi } from 'vitest'
import FileViewer from './FileViewer.vue'

const view = async (name: string, size = 100) => {
  const w = mount(FileViewer, { props: { title: name, url: '/api/files/view?path=x', name, size } })
  await flushPromises()
  return w
}

it('shows a text as text, one part at a time', async () => {
  const get = vi.fn(async () => new Response('<script>alert(1)</script>'))
  vi.stubGlobal('fetch', get)
  const w = await view('notes.txt', 3_000_000)
  expect(w.get('pre').text()).toBe('<script>alert(1)</script>')
  expect(w.find('script').exists()).toBe(false)
  await w.findAll('button').find((b) => b.text() === 'Show more')!.trigger('click')
  await flushPromises()
  const ranges = get.mock.calls.map((c) => (c as unknown as [string, RequestInit])[1].headers as { Range: string }).map((h) => h.Range)
  expect(ranges[0]).toMatch(/^bytes=0-\d+$/)
  expect(ranges[1]).toBe(`bytes=${Number(ranges[0]!.split('-')[1]) + 1}-${ranges[1]!.split('-')[1]}`)
})

it('gives a PDF no rights, and says what to do when the browser does not show it', async () => {
  const w = await view('manual.pdf')
  expect(w.get('iframe').attributes('sandbox')).toBe('')
  expect(w.text()).toContain('Download it instead')
})

it('says that a file is too large', async () => {
  vi.stubGlobal('fetch', vi.fn())
  const w = await view('disk.png', 9e12)
  expect(w.text()).toContain('Too large to show here')
  expect(fetch).not.toHaveBeenCalled()
})
