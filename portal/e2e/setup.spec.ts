import { readFileSync } from 'node:fs'
import { expect, test } from './box'

test('the Wi-Fi setup page joins a network on a phone', async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 740 })
  const joins: unknown[] = []
  await page.route('**/api/setup/**', async (r) => {
    if (r.request().method() === 'POST' && r.request().url().endsWith('/connect')) joins.push(r.request().postDataJSON())
    await r.fulfill({ json: { name: 'tapkvm', networks: [{ ssid: 'Home <b>', signal: 70, security: 'WPA2' }], error: null } })
  })
  // Only the setup hotspot serves this page: here it has the headers of the admin page.
  const html = readFileSync(new URL('../../crates/tapkvm-server/web/setup.html', import.meta.url), 'utf8')
  await page.route('**/setup.html', async (r) => r.fulfill({ response: await r.fetch(), body: html }))
  await page.goto('/setup.html')
  await page.getByRole('button', { name: /Home <b>/ }).click()
  await page.locator('#pw').fill('correct horse')
  await page.getByRole('button', { name: 'Connect' }).click()
  await expect(page.locator('#done')).toContainText('Home <b>')
  expect(joins).toEqual([{ ssid: 'Home <b>', password: 'correct horse' }])
  expect(await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)).toBeLessThanOrEqual(0)
})
