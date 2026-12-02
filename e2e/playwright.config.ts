import { defineConfig } from '@playwright/test';

const ci = !!process.env.CI;

// E2E_WORKERS: a number ("4") or a share of the CPU cores ("75%"); Playwright's default is 50%
const workersEnv = process.env.E2E_WORKERS?.trim();
const workers = workersEnv ? (/^\d+$/.test(workersEnv) ? Number(workersEnv) : workersEnv) : undefined;

export default defineConfig({
  testDir: './tests',
  // Every test runs in parallel, also within a file, and CI shards split the suite test by test
  // instead of file by file. Files whose tests build on each other say so with
  // test.describe.configure({ mode: 'serial' }) and still run in order.
  fullyParallel: true,
  workers,
  forbidOnly: ci,
  retries: ci ? 1 : 0,
  timeout: 60_000,
  reporter: ci
    ? [['list'], ['html', { open: 'never' }], ['junit', { outputFile: 'test-results/junit.xml' }]]
    : [['list'], ['html', { open: 'never' }]],
  use: {
    baseURL: process.env.BASE_URL ?? 'http://localhost:8080',
    ignoreHTTPSErrors: true,
    // CI runners have no GPU: WebGL is software-rendered, and the map's animated globe alone kept
    // the main thread busy enough to time out clicks. With reduced motion the app stops animating.
    reducedMotion: 'reduce',
    trace: 'retain-on-failure',
    screenshot: 'only-on-failure',
  },
  projects: [
    {
      name: 'api',
      testMatch: /auth-roles\.spec\.ts$/,
    },
    {
      name: 'desktop',
      testIgnore: [/auth-roles\.spec\.ts$/, /mobile-[^/]*\.spec\.ts$/, /destructive\.spec\.ts$/],
      use: { viewport: { width: 1920, height: 1080 } },
    },
    {
      // Pixel 10 Pro
      name: 'mobile',
      testMatch: /mobile-[^/]*\.spec\.ts$/,
      use: {
        viewport: { width: 412, height: 915 },
        deviceScaleFactor: 2.625,
        isMobile: true,
        hasTouch: true,
        userAgent:
          'Mozilla/5.0 (Linux; Android 16; Pixel 10 Pro) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.6778.39 Mobile Safari/537.36',
      },
    },
    {
      // Settings changes and purges other pages would notice: runs once everything else is done
      name: 'destructive',
      testMatch: /destructive\.spec\.ts$/,
      dependencies: ['api', 'desktop', 'mobile'],
      use: { viewport: { width: 1920, height: 1080 } },
    },
  ],
});
