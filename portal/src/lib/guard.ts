import { toast } from './dialogs'
import { signedOut } from './pure.js'

/** Did a person close the question, or did the session end? Neither is an error to show. */
export const isQuiet = (e: unknown) => signedOut(e as { status?: number; code?: string }) || (e as Error)?.message === 'cancelled'

/** Runs `fn` and shows its error as a note. */
export function guard<A extends unknown[]>(fn: (...a: A) => unknown) {
  return async (...a: A): Promise<void> => {
    try { await fn(...a) } catch (e) { if (!isQuiet(e)) toast((e as Error).message, true) }
  }
}
