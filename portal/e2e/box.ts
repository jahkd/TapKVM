import { execFileSync } from 'node:child_process'
import { expect, test as base, type Page } from '@playwright/test'

/** A one-time sign-in link of the test server, as `tapkvm-server admin login-code` gives it. */
export const signInLink = (user?: string) => {
  const out = execFileSync(process.env.TAPKVM_BIN!, ['admin', 'login-code', ...(user ? [user] : [])], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] })
  return `/#login-code=${/login-code=([\w-]+)/.exec(out)![1]}`
}
export async function signIn(page: Page, user?: string) {
  await page.goto(signInLink(user))
  await expect(page.locator('#btn-bell')).toBeVisible()
  // The page goes from "/" to its first page by itself. An address opened before that would lose.
  await expect(page).not.toHaveURL((u) => u.pathname === '/')
}
/** The link also unlocks the serious actions. A person who signs in with a password starts without that. */
export async function lock(page: Page) {
  await page.locator('#btn-elev-drop').click()
  await expect(page.locator('#btn-elev-drop')).toHaveCount(0)
}
/** A new account that is only in this permission group. */
export function newAccount(group: string) {
  const name = `e2e-${group.toLowerCase().replaceAll(' ', '-')}`
  const admin = (...args: string[]) => execFileSync(process.env.TAPKVM_BIN!, ['admin', 'user', ...args], { stdio: 'ignore' })
  admin('add', name, '--role', 'viewer')
  admin('groups', name, group)
  return name
}

/** Each test also fails for an error of the page, or for something that the content policy stops. */
export const test = base.extend<{ problems: string[] }>({
  problems: [async ({ page }, use) => {
    const problems: string[] = []
    page.on('pageerror', (e) => problems.push(e.message))
    page.on('console', (m) => {
      // The browser reports an answer such as 503 by itself. The page shows these answers.
      if (['error', 'warning'].includes(m.type()) && !m.text().startsWith('Failed to load resource')) problems.push(m.text())
    })
    await use(problems)
    expect(problems).toEqual([])
  }, { auto: true }],
})
export { expect }
