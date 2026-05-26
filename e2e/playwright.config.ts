import { defineConfig, devices } from '@playwright/test';

const storageState = './tests/.auth/storage-state.json';
const ciWorkersRaw = process.env.PW_CI_WORKERS;
const ciWorkers = Number.parseInt(ciWorkersRaw ?? '', 10);

export default defineConfig({
  testDir: './tests',
  fullyParallel: true,
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 2 : 0,
  workers: process.env.CI ? (Number.isFinite(ciWorkers) && ciWorkers > 0 ? ciWorkers : 2) : undefined,
  reporter: 'html',
  timeout: 45_000,
  expect: { timeout: 10_000 },
  use: {
    baseURL: process.env.BASE_URL || 'http://localhost:5173',
    trace: 'on-first-retry',
    screenshot: 'only-on-failure',
  },
  projects: [
    {
      name: 'setup',
      testMatch: /auth\.setup\.ts/,
    },
    {
      name: 'Mobile Chrome',
      dependencies: ['setup'],
      use: {
        storageState,
        // Pixel 10 Pro — 412×915 @2.625x
        userAgent: 'Mozilla/5.0 (Linux; Android 16; Pixel 10 Pro) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.6778.39 Mobile Safari/537.36',
        viewport: { width: 412, height: 915 },
        deviceScaleFactor: 2.625,
        isMobile: true,
        hasTouch: true,
      },
    },
    {
      name: 'Mobile Safari',
      dependencies: ['setup'],
      use: { ...devices['iPhone 15'], storageState },
    },
    {
      name: 'Mobile Landscape',
      dependencies: ['setup'],
      use: {
        storageState,
        // Pixel 10 Pro landscape
        userAgent: 'Mozilla/5.0 (Linux; Android 16; Pixel 10 Pro) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.6778.39 Mobile Safari/537.36',
        viewport: { width: 915, height: 412 },
        deviceScaleFactor: 2.625,
        isMobile: true,
        hasTouch: true,
      },
    },
    {
      name: 'Desktop Windows',
      dependencies: ['setup'],
      use: {
        ...devices['Desktop Chrome'],
        storageState,
        viewport: { width: 1920, height: 1080 },
      },
    },
  ],
  webServer: process.env.CI
    ? undefined
    : {
        command: 'npm run dev',
        cwd: '../frontend',
        url: 'http://localhost:5173',
        reuseExistingServer: true,
        timeout: 30_000,
      },
});
