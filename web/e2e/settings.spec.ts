import { expect, test } from '@playwright/test';
import { mock, open, testPath } from './helpers';

test('first run: choose, test, initialize, use', async ({ page }) => {
  await open(page, '#/', 'first-run');
  await expect(page.getByTestId('storage-pill')).toContainText('Set up');
  await page.getByRole('link', { name: 'Set up the folder' }).click();
  await expect(page.getByTestId('steps').locator('[aria-current=step]')).toHaveText('Choose');
  await testPath(page, '/mnt/models');
  await expect(page.getByTestId('test-result')).toContainText('It is a network file system');
  await expect(page.getByTestId('test-result')).toContainText('nfs4');
  await page.getByRole('button', { name: 'Initialize' }).click();
  const dialog = page.getByRole('alertdialog', { name: 'Initialize this folder?' });
  await expect(dialog).toContainText('.hgds-root');
  await dialog.getByRole('button', { name: 'Initialize folder' }).click();
  await page.getByRole('button', { name: 'Use this folder' }).click();
  await expect(page.getByText('This folder is in use')).toBeVisible();
  await expect(page.getByTestId('storage-pill')).toContainText('1.24 TB');
});

test('warns about a folder that is not on the network', async ({ page }) => {
  await open(page, '#/settings', 'first-run');
  await testPath(page, '/mnt/local');
  await expect(page.getByText('This folder is not on a network file system')).toBeVisible();
  await page.getByRole('button', { name: 'Initialize' }).click();
  await expect(page.getByRole('alertdialog')).toContainText('Warning: this folder is not on a network file system.');
});

test('missing, read-only and forbidden paths', async ({ page }) => {
  await open(page, '#/settings', 'first-run');
  await testPath(page, '/mnt/missing');
  await expect(page.getByTestId('test-result')).toContainText('The folder does not exist');
  await expect(page.getByRole('button', { name: 'Initialize' })).toHaveCount(0);
  await testPath(page, '/mnt/readonly');
  await expect(page.getByTestId('test-result')).toContainText('Permission denied');
  await page.getByLabel('Folder path').fill('/etc');
  await page.getByRole('button', { name: 'Test', exact: true }).click();
  await expect(page.getByText('This path is not allowed')).toBeVisible();
  await expect(page.getByLabel('Folder path')).toHaveAttribute('aria-invalid', 'true');
});

test('an edit hides an old result', async ({ page }) => {
  await open(page, '#/settings');
  await testPath(page, '/mnt/models');
  await page.getByLabel('Folder path').fill('/mnt/models2');
  await expect(page.getByTestId('test-result')).toHaveCount(0);
});

test('parallel files are saved', async ({ page }) => {
  await open(page, '#/settings');
  await page.getByRole('radio', { name: '8', exact: true }).check();
  await expect(page.getByTestId('announcer')).toContainText('8 files at the same time');
});

// The page loads the settings when it opens. A choice that is made meanwhile must win.
for (const order of ['before', 'after'] as const) {
  test(`old settings that arrive ${order} the save ends do not undo a choice`, async ({ page }) => {
    await open(page, '#/');
    await expect(page.getByTestId('storage-pill')).toContainText('1.24 TB');
    await mock(page, (world) => {
      world.hold('GET /settings');
      world.hold('PUT /settings');
    });
    await page.getByRole('link', { name: 'Settings', exact: true }).first().click();
    await expect.poll(() => mock(page, (world) => world.held('GET /settings'))).toBe(1);
    const eight = page.getByRole('radio', { name: '8', exact: true });
    await eight.check();
    await expect.poll(() => mock(page, (world) => world.held('PUT /settings'))).toBe(1);
    const release = [
      () => mock(page, (world) => world.release('GET /settings')),
      () => mock(page, (world) => world.release('PUT /settings')),
    ];
    if (order === 'after') release.reverse();
    for (const arrive of release) {
      await arrive();
      await page.waitForTimeout(200);
      await expect(eight).toBeChecked();
    }
    await expect(page.getByTestId('announcer')).toContainText('8 files at the same time');
  });
}

test('token state', async ({ page }) => {
  await open(page, '#/settings');
  await expect(page.getByText('A token is set')).toBeVisible();
  await open(page, '#/settings', 'no-token');
  await expect(page.getByText('No token is set')).toBeVisible();
});

for (const [scenario, text] of [
  ['not-initialized', 'The download folder is not initialized'],
  ['unavailable', 'The download folder is not reachable'],
  ['stalled', 'The download folder is not responding'],
] as const) {
  test(`storage state: ${scenario}`, async ({ page }) => {
    await open(page, '#/', scenario);
    await expect(page.getByText(text, { exact: true })).toBeVisible();
    await page.getByRole('link', { name: 'Open settings' }).click();
    await expect(page.getByRole('heading', { name: 'Settings', level: 1 })).toBeVisible();
  });
}

test('settings error', async ({ page }) => {
  await open(page, '#/settings', 'settings-fail');
  await expect(page.getByRole('heading', { name: 'The server had an error' })).toBeVisible();
});

test('theme follows the system and can be overridden', async ({ page }) => {
  await page.emulateMedia({ colorScheme: 'dark' });
  await open(page, '#/settings');
  const root = page.locator('html');
  await expect(root).toHaveAttribute('data-theme', 'dark');
  await page.emulateMedia({ colorScheme: 'light' });
  await expect(root).toHaveAttribute('data-theme', 'light');
  await page.getByRole('radio', { name: 'Dark' }).check();
  await expect(root).toHaveAttribute('data-theme', 'dark');
  expect(await page.evaluate(() => localStorage.getItem('hgds.theme'))).toBe('dark');
  await page.reload();
  await expect(root).toHaveAttribute('data-theme', 'dark');
  await page.getByRole('radio', { name: 'System' }).check();
  await expect(root).toHaveAttribute('data-theme', 'light');
});

test('the hint says that the allowed folder itself can be used', async ({ page }) => {
  await open(page, '#/settings');
  const path = page.getByLabel('Folder path');
  await expect(page.getByText('Use one of these folders or a folder below it: /mnt, /srv/nfs')).toBeVisible();
  // The example is an allowed folder. A name after it would suggest /mnt/models/models.
  await expect(path).toHaveAttribute('placeholder', '/mnt');
  await path.fill('/etc');
  await page.getByRole('button', { name: 'Test', exact: true }).click();
  await expect(page.getByText('Choose an allowed folder, or a folder below it.')).toBeVisible();
});
