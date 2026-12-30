import { defineConfig } from '@playwright/test'

// scripts/test-portal.sh starts a server for these tests and sets TAPKVM_URL.
export default defineConfig({
  testDir: 'e2e',
  fullyParallel: true,
  workers: 4,
  forbidOnly: true,
  timeout: 30_000,
  reporter: 'line',
  use: { baseURL: process.env.TAPKVM_URL, channel: 'chrome', ignoreHTTPSErrors: true, screenshot: 'only-on-failure' },
})
