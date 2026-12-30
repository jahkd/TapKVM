import { post } from './api'
import { openDialog } from './ask'

export type ConsoleKind = 'terminal' | 'console'
/** Opens the web terminal or the serial console. `run`: a command that is typed when the prompt appears. */
export async function openTerminal(kind: ConsoleKind = 'terminal', { run = '', as = '' } = {}): Promise<void> {
  const { token } = await post(`/api/${kind}/token`) // asks to unlock when necessary
  // The terminal loads only when it opens: most visits do not need it.
  const { default: TerminalDialog } = await import('@/components/TerminalDialog.vue')
  // A close of the window is its normal end.
  await openDialog(TerminalDialog, { kind, token, run, as }).catch(() => {})
}
