import { defineConfig, devices } from '@playwright/test';

// The interface inside the real server binary, with a small fake Hugging Face. See docs/design.md.
// HGDS_SERVER_BIN picks another binary, HGDS_REAL_PORT the first of 16 ports.
export default defineConfig({
  testDir: './e2e-real',
  globalSetup: './e2e-real/global-setup.ts',
  workers: 4,
  fullyParallel: true,
  forbidOnly: Boolean(process.env.CI),
  retries: 0,
  timeout: 90_000,
  reporter: [['list']],
  outputDir: './test-results/real',
  expect: { timeout: 10_000 },
  use: {
    ...devices['Desktop Chrome'],
    viewport: { width: 1280, height: 860 },
    launchOptions: { executablePath: process.env.CHROMIUM_PATH || undefined },
    reducedMotion: 'reduce',
    trace: 'retain-on-failure',
  },
});
