import { beforeEach, expect, it, vi } from 'vitest'
import { confirmDialog, confirmState, toast, toasts } from './dialogs'

beforeEach(() => { vi.useFakeTimers(); toasts.length = 0 })

it('shows the same note once and keeps an error longer', () => {
  toast('Saved'); toast('Saved'); toast('No answer', true)
  expect(toasts.map((t) => t.text)).toEqual(['Saved', 'No answer'])
  vi.advanceTimersByTime(3600)
  expect(toasts.map((t) => t.text)).toEqual(['No answer'])
  vi.advanceTimersByTime(3600)
  expect(toasts).toHaveLength(0)
})

it('answers false when the question is closed and true only for the action', async () => {
  const no = confirmDialog('Delete it?')
  confirmState.value!.answer(false)
  expect(await no).toBe(false)
  const yes = confirmDialog('Delete it?', { danger: true })
  expect(confirmState.value!.danger).toBe(true)
  confirmState.value!.answer(true)
  expect(await yes).toBe(true)
  expect(confirmState.value).toBeNull()
})

it('returns the optional box with the answer', async () => {
  const p = confirmDialog('Reset it?', { option: 'Also sign out their apps' })
  confirmState.value!.ticked = true
  confirmState.value!.answer(true)
  expect(await p).toEqual({ option: true })
})
