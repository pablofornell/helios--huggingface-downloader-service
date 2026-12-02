import { expect, test } from '@playwright/test';
import { open } from './helpers';

test('lists, filters and copies the path', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await open(page, '#/library');
  await expect(page.getByTestId('library').getByRole('listitem')).toHaveCount(5);
  await page.getByLabel('Filter by name').fill('whisper');
  await expect(page.getByTestId('library').getByRole('listitem')).toHaveCount(1);
  await page.getByRole('button', { name: 'Copy path of openvoice/whisper-grande-v3' }).click();
  await expect(page.getByTestId('announcer')).toHaveText('Copied');
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe('/mnt/models/openvoice/whisper-grande-v3');
  await page.getByLabel('Filter by name').fill('zzz');
  await expect(page.getByText('No model matches this filter.')).toBeVisible();
});

test('remove says that the files stay', async ({ page }) => {
  await open(page, '#/library');
  await page.getByRole('button', { name: 'Remove fjord/rerank-fjord-m from history' }).click();
  const dialog = page.getByRole('alertdialog');
  await expect(dialog).toContainText('The model files stay on the server');
  await expect(dialog).toContainText('/mnt/models/fjord/rerank-fjord-m');
  await dialog.getByRole('button', { name: 'Remove from history' }).click();
  await expect(page.getByTestId('library').getByRole('listitem')).toHaveCount(4);
  await expect(page.getByText('The files are still on the server.')).toHaveCount(1);
});

test('empty, loading and lost', async ({ page }) => {
  await open(page, '#/library', 'empty');
  await expect(page.getByRole('heading', { name: 'Your library is empty' })).toBeVisible();
  await open(page, '#/library', 'slow');
  await expect(page.getByTestId('skeletons')).toBeVisible();
  await open(page, '#/library', 'lost');
  await expect(page.getByText('No connection to the server')).toBeVisible();
});

test('downloads into the same folder count as one model, and shared files once', async ({ page }) => {
  await open(page, '#/library', 'twice');
  await expect(page.getByTestId('library').getByRole('listitem')).toHaveCount(4);
  // Orion: Q4_K_M 4.92 GB (twice, counted once) and Q8_0 8.54 GB in one folder. Fjord: 16.8 GB.
  await expect(page.locator('main h1 + p')).toHaveText('2 models, 30.2 GB');
});
