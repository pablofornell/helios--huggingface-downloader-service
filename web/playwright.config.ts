import { defineConfig, devices } from '@playwright/test';

// CHROMIUM_PATH points to a browser when the matching Playwright build is not installed.
const executablePath = process.env.CHROMIUM_PATH || undefined;
const MOCK_PORT = Number(process.env.HGDS_E2E_PORT ?? 5187);
const DIST_PORT = MOCK_PORT + 1;

export default defineConfig({
  testDir: './e2e',
  workers: 4,
  fullyParallel: true,
  forbidOnly: Boolean(process.env.CI),
  retries: 0,
  reporter: [['list']],
  expect: { timeout: 7000 },
  use: {
    ...devices['Desktop Chrome'],
    viewport: { width: 1280, height: 860 },
    launchOptions: { executablePath },
    reducedMotion: 'reduce',
  },
  projects: [
    { name: 'mock', testIgnore: /dist\.spec/, use: { baseURL: `http://localhost:${MOCK_PORT}` } },
    { name: 'dist', testMatch: /dist\.spec/, use: { baseURL: `http://localhost:${DIST_PORT}` } },
  ],
  webServer: [
    {
      command: `pnpm exec vite --port ${MOCK_PORT} --strictPort`,
      env: { VITE_MOCK: '1' },
      port: MOCK_PORT,
      reuseExistingServer: false,
    },
    {
      // VITE_MOCK=1 on purpose: the mock must stay out of a build even then.
      command: `node e2e/serve-dist.mjs ${DIST_PORT}`,
      env: { VITE_MOCK: '1' },
      port: DIST_PORT,
      reuseExistingServer: false,
      timeout: 60_000,
    },
  ],
});
