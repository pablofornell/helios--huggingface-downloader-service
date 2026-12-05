import { expect, test, type Page } from '@playwright/test';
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

/* ----------------------------------------------------- dataset folder */

const datasetCard = (page: Page) => page.getByTestId('datasets-folder');

async function testDatasetPath(page: Page, path: string): Promise<void> {
  const card = datasetCard(page);
  await card.getByRole('textbox', { name: 'Dataset folder path' }).fill(path);
  await card.getByRole('button', { name: 'Test the dataset folder' }).click();
}

const jobsOnServer = (page: Page) =>
  page.evaluate(async () => ((await (await fetch('/api/jobs')).json()) as { jobs: { kind: string; model_id: string; destination: string }[] }).jobs);

test('dataset folder: choose, initialize, use, then move the old datasets', async ({ page }) => {
  await open(page, '#/settings', 'datasets');
  const card = datasetCard(page);
  await expect(card).toContainText('Datasets go to /mnt/models/datasets');
  await expect(card).toContainText('In the download folder');
  await expect(card.getByTestId('datasets-elsewhere')).toHaveCount(0);

  // The form opens and closes from the keyboard, and the focus follows.
  const choose = card.getByRole('button', { name: 'Choose a folder' });
  await choose.click();
  await expect(choose).toHaveAttribute('aria-expanded', 'true');
  const field = card.getByRole('textbox', { name: 'Dataset folder path' });
  await expect(field).toBeFocused();
  await card.getByRole('button', { name: 'Cancel' }).click();
  await expect(field).toHaveCount(0);
  await expect(choose).toBeFocused();
  await expect(choose).toHaveAttribute('aria-expanded', 'false');
  await page.keyboard.press('Enter');
  await expect(field).toBeFocused();

  await testDatasetPath(page, '/srv/nfs/datasets');
  await expect(page.getByTestId('datasets-test-result')).toContainText('It is not initialized yet');
  // The download folder has its own result and steps; they did not change.
  await expect(page.getByTestId('test-result')).toHaveCount(0);
  await card.getByRole('button', { name: 'Initialize' }).click();
  const init = page.getByRole('alertdialog', { name: 'Initialize this folder?' });
  await expect(init).toContainText('/srv/nfs/datasets');
  await init.getByRole('button', { name: 'Initialize folder' }).click();
  await card.getByRole('button', { name: 'Use this folder' }).click();

  await expect(page.getByTestId('announcer')).toContainText('The dataset folder is saved. 2 downloaded datasets are still in the old folder.');
  await expect(card).toContainText('Datasets go to /srv/nfs/datasets');
  await expect(card).toContainText('Own folder');
  await expect(field).toHaveCount(0);
  await expect(card.getByRole('button', { name: 'Change' })).toBeFocused();
  await expect(page.getByText('Datasets go to the dataset folder.')).toBeVisible();
  const saved = (await mock(page, (world) => world.requests)).filter((item) => item.method === 'PUT' && item.path === '/settings');
  expect(saved.at(-1)?.body).toEqual({ datasets_path: '/srv/nfs/datasets' });

  const notice = card.getByTestId('datasets-elsewhere');
  await expect(notice).toContainText('2 downloaded datasets are still in the old folder');
  await notice.getByRole('button', { name: 'Move them' }).click();
  const move = page.getByRole('alertdialog', { name: 'Move 2 datasets?' });
  await expect(move).toContainText('Datasets with an unfinished download stay where they are.');
  await expect(move).toContainText('/srv/nfs/datasets');
  await move.getByRole('button', { name: 'Move datasets' }).click();

  await expect(page.getByTestId('announcer')).toContainText('Moved 2 datasets. 3 datasets skipped: unfinished downloads stay where they are.');
  await expect(notice).toHaveCount(0);
  await expect(card.getByRole('heading', { name: 'Dataset folder' })).toBeFocused();

  const jobs = await jobsOnServer(page);
  const where = (id: string) => jobs.find((job) => job.kind === 'dataset' && job.model_id === id)?.destination;
  expect(where('quiz-mini')).toBe('/srv/nfs/datasets/quiz-mini');
  expect(where('northwind/instruct-mix-2')).toBe('/srv/nfs/datasets/northwind/instruct-mix-2');
  // Unfinished downloads stay.
  expect(where('opticon/street-objects')).toBe('/mnt/models/datasets/opticon/street-objects');
});

test('dataset folder: a folder inside the download folder is refused before the test', async ({ page }) => {
  await open(page, '#/settings');
  const card = datasetCard(page);
  await card.getByRole('button', { name: 'Choose a folder' }).click();
  for (const path of ['/mnt/models/datasets', '/mnt/models', '/mnt']) {
    await testDatasetPath(page, path);
    await expect(page.locator('#datasets-path-problem')).toContainText('The two folders overlap.');
    await expect(card.getByRole('textbox', { name: 'Dataset folder path' })).toHaveAttribute('aria-invalid', 'true');
  }
  expect((await mock(page, (world) => world.requests)).filter((item) => item.path === '/storage/test')).toHaveLength(0);
  await card.getByRole('textbox', { name: 'Dataset folder path' }).fill('/mnt/models-datasets');
  await expect(page.locator('#datasets-path-problem')).toBeEmpty();
});

test('dataset folder: the server refuses folders that overlap', async ({ page }) => {
  await open(page, '#/settings');
  const card = datasetCard(page);
  await card.getByRole('button', { name: 'Choose a folder' }).click();
  await testDatasetPath(page, '/srv/nfs/datasets');
  await card.getByRole('button', { name: 'Initialize' }).click();
  await page.getByRole('alertdialog').getByRole('button', { name: 'Initialize folder' }).click();
  await expect(card.getByRole('button', { name: 'Use this folder' })).toBeVisible();
  // Meanwhile, another tab moves the download folder around the dataset folder.
  await page.evaluate(async () => {
    await fetch('/api/storage/initialize', { method: 'POST', body: JSON.stringify({ path: '/srv/nfs' }) });
    await fetch('/api/settings', { method: 'PUT', body: JSON.stringify({ download_path: '/srv/nfs' }) });
  });
  await card.getByRole('button', { name: 'Use this folder' }).click();
  const problem = page.locator('#datasets-path-problem');
  await expect(problem).toContainText('This folder cannot be used. The server gives this reason:');
  await expect(problem).toContainText('must not be the same or inside each other');
  await expect(card).toContainText('In the download folder');
});

test('dataset folder: clear it', async ({ page }) => {
  await open(page, '#/settings', 'datasets-folder');
  const card = datasetCard(page);
  await expect(card).toContainText('Datasets go to /srv/nfs/datasets');
  await card.getByRole('button', { name: 'Clear' }).click();
  const dialog = page.getByRole('alertdialog', { name: 'Clear the dataset folder?' });
  await expect(dialog).toContainText('New datasets go to /mnt/models/datasets again.');
  await expect(dialog).toContainText('The datasets in /srv/nfs/datasets stay there.');
  await dialog.getByRole('button', { name: 'Clear folder' }).click();
  await expect(page.getByTestId('announcer')).toContainText('The dataset folder is cleared. New datasets go to /mnt/models/datasets.');
  await expect(card).toContainText('Datasets go to /mnt/models/datasets');
  await expect(card.getByTestId('datasets-elsewhere')).toHaveCount(0);
  await expect(card.getByRole('button', { name: 'Clear' })).toHaveCount(0);
  await expect(card.getByRole('button', { name: 'Choose a folder' })).toBeFocused();
  const saved = (await mock(page, (world) => world.requests)).filter((item) => item.method === 'PUT' && item.path === '/settings');
  expect(saved.at(-1)?.body).toEqual({ datasets_path: '' });
});

test('dataset folder: a move that fails names the dataset and keeps the notice', async ({ page }) => {
  await open(page, '#/settings', 'datasets-move-fail');
  const notice = datasetCard(page).getByTestId('datasets-elsewhere');
  await notice.getByRole('button', { name: 'Move them' }).click();
  await page.getByRole('alertdialog').getByRole('button', { name: 'Move datasets' }).click();
  const told = page.getByTestId('announcer');
  await expect(told).toContainText('1 dataset could not be moved. Moved 1 dataset. quiz-mini: rename /mnt/models/datasets/quiz-mini: Directory not empty (os error 39).');
  await expect(notice).toContainText('1 downloaded dataset is still in the old folder');
  await expect(notice.getByRole('button', { name: 'Move it' })).toBeEnabled();
});

test('dataset folder: an older server shows no dataset folder', async ({ page }) => {
  await open(page, '#/settings', 'old-server');
  await expect(page.getByRole('heading', { name: 'Download folder' })).toBeVisible();
  await expect(datasetCard(page)).toHaveCount(0);
});

test('download folder: a folder that overlaps the dataset folder is refused before the test', async ({ page }) => {
  await open(page, '#/settings', 'datasets-folder');
  for (const path of ['/srv/nfs', '/srv/nfs/datasets', '/srv/nfs/datasets/models']) {
    await page.getByLabel('Folder path', { exact: true }).fill(path);
    await page.getByRole('button', { name: 'Test', exact: true }).click();
    await expect(page.locator('#path-problem')).toContainText('The two folders overlap. The download folder and the dataset folder must be apart');
    await expect(page.getByLabel('Folder path', { exact: true })).toHaveAttribute('aria-invalid', 'true');
  }
  expect((await mock(page, (world) => world.requests)).filter((item) => item.path === '/storage/test')).toHaveLength(0);
});
