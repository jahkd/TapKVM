import { reactive, shallowRef } from 'vue'

export interface Toast { id: number; text: string; err: boolean }
export const toasts = reactive<Toast[]>([])
let toastId = 0

/** A short note at the bottom of the page. An error stays longer. */
export function toast(message: unknown, err = false) {
  const text = String(message)
  // Several parts of a page can fail for one reason: the note shows once.
  const same = toasts.findIndex((t) => t.text === text)
  if (same >= 0) toasts.splice(same, 1)
  const id = ++toastId
  toasts.push({ id, text, err })
  setTimeout(() => {
    const i = toasts.findIndex((t) => t.id === id)
    if (i >= 0) toasts.splice(i, 1)
  }, err ? 7000 : 3500)
}

export interface ConfirmOptions {
  title?: string
  action?: string
  danger?: boolean
  /** The action waits until a box is ticked: for steps that are hard to undo. */
  check?: boolean
  checkLabel?: string
  /** A box that can stay empty. The answer is then `{ option }`. */
  option?: string
}
export type ConfirmAnswer = boolean | { option: boolean }
export interface ConfirmState extends Required<ConfirmOptions> {
  message: string
  ticked: boolean
  answer: (yes: boolean) => void
}
export const confirmState = shallowRef<ConfirmState | null>(null)

/** A yes or no question in the page's own dialog. */
export function confirmDialog(message: string, o: ConfirmOptions = {}): Promise<ConfirmAnswer> {
  confirmState.value?.answer(false)
  return new Promise((resolve) => {
    const state: ConfirmState = reactive({
      title: 'Are you sure?', action: 'Continue', danger: false, check: false, checkLabel: 'I understand', option: '', ...o,
      message,
      ticked: false,
      answer(yes: boolean) {
        if (confirmState.value === state) confirmState.value = null
        resolve(yes && state.option ? { option: state.ticked } : yes)
      },
    })
    confirmState.value = state
  })
}
