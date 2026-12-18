import { expect, test } from '@playwright/test';
import { AURORA, open, ORION, overflow, testPath } from './helpers';

const LONG = '#/model/halden/Kestrel-Coder-14B-Instruct-2611-with-a-very-long-model-name-for-layout-tests';
const screens: [string, string][] = [
  ['#/', 'login'],
  ['#/', 'default'],
  ['#/?q=finetune&library=gguf&task=text-generation', 'default'],
  ['#/', 'first-run'],
  ['#/', 'hf-down'],
  [AURORA, 'default'],
  [ORION, 'full'],
  [LONG, 'gated'],
  ['#/model/meridian-ai/Solstice-70B', 'gated'],
  ['#/model/meridian-ai/Solstice-70B', 'access-fail'],
  ['#/settings', 'no-token'],
  ['#/model/lumen-labs/lumen-diffusion-xl', 'empty'],
  ['#/model/a/b', 'default'],
  ['#/?kind=dataset', 'datasets'],
  ['#/?kind=dataset&library=parquet&task=time-series-forecasting', 'datasets'],
  ['#/dataset/marketlab/ticks-by-day', 'datasets'],
  ['#/dataset/northwind/instruct-mix-2', 'datasets'],
  ['#/dataset/meridian-ai/solstice-prompts', 'empty'],
  ['#/dataset/halden/code-review-comments-with-a-very-long-dataset-name-for-layout-tests', 'empty'],
  ['#/downloads', 'datasets'],
  ['#/library', 'datasets'],
  ['#/downloads', 'default'],
  ['#/downloads', 'waiting-storage'],
  ['#/library', 'default'],
  ['#/library', 'preview'],
  ['#/settings', 'default'],
  ['#/settings', 'first-run'],
];

for (const width of [360, 768, 1024, 1280, 1440, 2200]) {
  test(`no horizontal overflow at ${width}px`, async ({ page }) => {
    test.setTimeout(150_000);
    await page.setViewportSize({ width, height: 800 });
    for (const [hash, scenario] of screens) {
      await open(page, hash, scenario);
      await expect(page.getByRole('heading').first()).toBeAttached();
      await page.waitForTimeout(350);
      expect(await overflow(page), `${scenario} ${hash}`).toBeLessThanOrEqual(0);
    }
  });
}

test('dialogs and the palette fit at 360px', async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 640 });
  await open(page, '#/settings', 'first-run');
  await testPath(page, '/mnt/local');
  await page.getByRole('button', { name: 'Initialize' }).click();
  const box = await page.getByRole('alertdialog').boundingBox();
  expect(box!.x).toBeGreaterThanOrEqual(0);
  expect(box!.x + box!.width).toBeLessThanOrEqual(360);
  expect(box!.y + box!.height).toBeLessThanOrEqual(640);
  await page.keyboard.press('Escape');
  await page.keyboard.press('Control+k');
  const palette = await page.getByRole('dialog').boundingBox();
  expect(palette!.x + palette!.width).toBeLessThanOrEqual(360);
});

test('on a phone the filters open and the tab bar navigates', async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 740 });
  await open(page);
  await page.getByRole('button', { name: 'Filters' }).click();
  await page.getByRole('button', { name: 'Text Generation' }).click();
  await expect(page.getByRole('button', { name: 'Filters, 1 active' })).toBeVisible();
  await page.getByRole('navigation', { name: 'Main' }).last().getByRole('link', { name: /Library/ }).click();
  await expect(page.getByRole('heading', { name: 'Library' })).toBeVisible();
  await expect(page.getByTestId('storage-pill')).toBeVisible();
});

test('storage status is visible on every screen', async ({ page }) => {
  for (const width of [360, 1280]) {
    await page.setViewportSize({ width, height: 740 });
    for (const hash of ['#/', AURORA, '#/downloads', '#/library', '#/settings']) {
      await open(page, hash);
      await expect(page.getByTestId('storage-pill')).toContainText('1.24 TB');
    }
  }
});

test('reduced motion stops the sun', async ({ page }) => {
  await page.clock.setFixedTime(new Date('2026-06-21T12:00:00Z'));
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await open(page, '#/downloads');
  const turns = page.getByTestId('job-hero').locator('g.rays');
  expect(await turns.evaluate((el) => getComputedStyle(el).animationIterationCount)).toBe('1');
});
