import { expect, signIn, test } from './box'

test('an address opens its card, and scrolling changes the address', async ({ page }) => {
  await signIn(page)
  await page.goto('/system/jobs#updates')
  const card = page.locator('[data-section="updates"]')
  await expect(card).toBeInViewport()
  await expect(page).toHaveURL(/\/system\/jobs#updates$/)
  await page.goto('/settings/network')
  await expect(page.locator('[data-section]').nth(2)).toBeVisible()
  await page.mouse.move(700, 500)
  await expect(async () => {
    await page.mouse.wheel(0, 500)
    expect(new URL(page.url()).hash).not.toBe('')
  }).toPass()
  const id = decodeURIComponent(new URL(page.url()).hash.slice(1))
  await expect(page.locator(`[data-section="${id}"]`)).toBeInViewport()
})

test('an address of the old page goes to the new one, and Back works', async ({ page }) => {
  await signIn(page)
  await page.goto('/#system/jobs')
  await expect(page).toHaveURL(/\/system\/jobs$/)
  await page.locator('nav a[href="/files"]').click()
  await expect(page).toHaveURL(/\/files$/)
  await page.goBack()
  await expect(page).toHaveURL(/\/system\/jobs/)
})

test('a reload stays on the page and signed in', async ({ page }) => {
  await signIn(page)
  await page.goto('/settings/video')
  await page.reload()
  await expect(page).toHaveURL(/\/settings\/video/)
  await expect(page.locator('main .card').first()).toBeVisible()
})
