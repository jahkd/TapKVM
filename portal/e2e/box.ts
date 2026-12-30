import { execFileSync } from 'node:child_process'
import { expect, test as base, type Page } from '@playwright/test'

/** A one-time sign-in link of the test server, as `tapkvm-server admin login-code` gives it. */
export const signInLink = () => {
  const out = execFileSync(process.env.TAPKVM_BIN!, ['admin', 'login-code'], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] })
  return `/#login-code=${/login-code=([\w-]+)/.exec(out)![1]}`
}
export async function signIn(page: Page) {
  await page.goto(signInLink())
  await expect(page.locator('#btn-bell')).toBeVisible()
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
