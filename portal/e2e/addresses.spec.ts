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

// The apps give the page only to requests with their cookie (D185). The browser asks for the
// manifest without cookies, unless the link says otherwise.
test('the browser asks for the manifest with the cookies of the page', async ({ page, context, baseURL }) => {
  await context.addCookies([{ name: 'tapkvm_page_test', value: 'secret', url: baseURL!, httpOnly: true, sameSite: 'Strict' }])
  const asked = page.waitForRequest('**/manifest.webmanifest')
  await page.goto('/')
  const cdp = await context.newCDPSession(page)
  await cdp.send('Page.getAppManifest')
  expect((await (await asked).allHeaders()).cookie ?? '').toContain('tapkvm_page_test=secret')
})
