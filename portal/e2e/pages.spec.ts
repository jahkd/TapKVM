import { expect, lock, newAccount, signIn, test } from './box'

const SIZES = { desktop: { width: 1440, height: 900 }, tablet: { width: 820, height: 1180 }, phone: { width: 360, height: 740 } }
for (const [name, viewport] of Object.entries(SIZES)) {
  test(`every page of the menu opens and fits a ${name}`, async ({ page }) => {
    test.setTimeout(60_000)
    await page.setViewportSize(viewport)
    await signIn(page)
    await lock(page)
    const links = await page.locator('nav a[href^="/"]').evaluateAll((all) => [...new Set(all.map((a) => a.getAttribute('href')!))])
    const pages = links.filter((l) => !links.some((x) => x.startsWith(`${l}/`)))
    expect(pages.length).toBeGreaterThan(20)
    for (const path of pages) {
      await page.goto(path)
      await expect(page.locator('main .card, main video, main canvas').first(), path).toBeVisible()
      if (path !== '/files') await expect(page.locator('main').getByText('Loading…', { exact: true }), path).toHaveCount(0)
      // Opening a page asks for nothing. Files reads the whole disk as root: it asks first.
      const asks = page.locator('dialog[open]')
      if (path === '/files') {
        await expect(asks).toContainText('Confirm with your')
        await page.keyboard.press('Escape')
        await expect(page.locator('#fm-table')).toContainText('locked')
      }
      await page.waitForLoadState('networkidle')
      await expect(asks, `${path} opens a question by itself`).toHaveCount(0)
      const wide = await page.evaluate(() => document.documentElement.scrollWidth - innerWidth)
      expect(wide, `${path} is wider than the screen`).toBeLessThanOrEqual(0)
      // Text is not cut in a button. (A "?" has a touch area that is larger than its circle.)
      const cut = await page.locator('main button:not(.hint-btn)').evaluateAll((all) => all.filter((b) => b.getClientRects().length && b.scrollWidth > b.clientWidth + 1).map((b) => b.textContent))
      expect(cut, `${path}: buttons with cut text`).toEqual([])
    }
  })
}

// What each group sees: only pages that open, and no request that the box refuses.
for (const group of ['Operator', 'Auditor', 'Security officer', 'User manager', 'System administrator']) {
  test(`every page of the menu opens for the group ${group}`, async ({ page }) => {
    test.setTimeout(60_000)
    await signIn(page, newAccount(group))
    await lock(page)
    const refused: string[] = []
    page.on('response', async (r) => {
      if (r.status() !== 403) return
      const why = await r.json().catch(() => ({}))
      if (why.code !== 'elevation_required') refused.push(`${new URL(page.url()).pathname}: ${new URL(r.url()).pathname}`)
    })
    const links = await page.locator('nav a[href^="/"]').evaluateAll((all) => [...new Set(all.map((a) => a.getAttribute('href')!))])
    expect(links.length).toBeGreaterThan(2)
    for (const path of links) {
      await page.goto(path)
      await expect(page.locator('main .card, main video, main canvas').first(), path).toBeVisible()
      await page.waitForLoadState('networkidle')
      if (path !== '/files') await expect(page.locator('dialog[open]'), `${path} opens a question by itself`).toHaveCount(0)
    }
    expect(refused).toEqual([])
  })
}
