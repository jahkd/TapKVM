import { expect, signIn, test } from './box'

test('the preview shows the picture of the source', async ({ page }) => {
  await signIn(page)
  await page.goto('/preview')
  await page.locator('#pv-start').click()
  // The test picture is not one flat colour.
  await expect(async () => {
    const colours = await page.locator('main canvas').first().evaluate((c: HTMLCanvasElement) => {
      const copy = document.createElement('canvas')
      copy.width = 64; copy.height = 36
      const cx = copy.getContext('2d')!
      cx.drawImage(c, 0, 0, 64, 36)
      const d = cx.getImageData(0, 0, 64, 36).data
      return new Set(Array.from({ length: d.length / 4 }, (_, i) => `${d[i * 4]! >> 5},${d[i * 4 + 1]! >> 5},${d[i * 4 + 2]! >> 5}`)).size
    })
    expect(colours).toBeGreaterThan(4)
  }).toPass({ timeout: 15_000 })
  await page.locator('#pv-stop').click()
  await expect(page.locator('#pv-start')).toBeEnabled()
})

test('the terminal shows what the shell writes, and sends what a person types', async ({ page }) => {
  await signIn(page)
  const state = { enabled: true, users: ['pi'], accounts: ['pi'], policy: { allowed: true, users: ['pi'] } }
  await page.route('**/api/terminal', (r) => r.fulfill({ json: state }))
  await page.route('**/api/terminal/token', (r) => r.fulfill({ json: { token: 't' } }))
  await page.route('**/api/session', async (r) => { const a = await r.fetch(); await r.fulfill({ response: a, json: { ...(await a.json()), elevated: true, elevated_secs: 900 } }) })
  const typed: string[] = []
  await page.routeWebSocket('**/api/terminal/ws', (ws) => {
    ws.onMessage((m) => {
      if (typeof m === 'string') { if (JSON.parse(m).token === 't') ws.send(Buffer.from('pi@box:~$ ')); return }
      typed.push(m.toString())
      ws.send(m)
    })
  })
  await page.goto('/system/shell')
  await page.getByRole('button', { name: 'Open terminal' }).click()
  const screen = page.locator('.term-box .xterm-rows')
  await expect(screen).toContainText('pi@box')
  await page.keyboard.type('uptime')
  await expect(screen).toContainText('uptime')
  expect(typed.join('')).toBe('uptime')
  await page.keyboard.press('Escape')
  await page.getByRole('button', { name: 'Close' }).click()
  await expect(page.locator('.term-box')).toHaveCount(0)
})
