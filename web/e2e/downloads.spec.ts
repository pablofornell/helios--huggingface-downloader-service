import { expect, test } from '@playwright/test';
import { open } from './helpers';

test('shows speed, progress, files and time left', async ({ page }) => {
  await open(page, '#/downloads');
  const hero = page.getByTestId('job-hero');
  await expect(page.getByTestId('total-speed')).toHaveText('94.3 MB/s');
  await expect(hero).toContainText('8 min left');
  await expect(hero.getByRole('progressbar', { name: 'Progress of northwind/Aurora-30B-Instruct' })).toHaveAttribute('aria-valuenow', /\d+/);
  await expect(hero.getByTestId('job-files').getByRole('listitem')).toHaveCount(6);
  await hero.getByRole('button', { name: 'Show all 27 files' }).click();
  await expect(hero.getByTestId('job-files').getByRole('listitem')).toHaveCount(27);
  await expect(page).toHaveTitle(/^\d+% · Downloads · HDS$/);
});

test('numbers move with the event stream', async ({ page }) => {
  await open(page, '#/downloads', 'default', false);
  const speed = page.getByTestId('total-speed');
  await expect(speed).not.toHaveText('94.3 MB/s');
  const first = await speed.textContent();
  await expect(speed).not.toHaveText(first!);
});

test('pause, resume and retry', async ({ page }) => {
  await open(page, '#/downloads');
  await page.getByRole('button', { name: 'Pause northwind/Aurora-30B-Instruct' }).click();
  await expect(page.getByTestId('job-paused')).toHaveCount(2);
  await page.getByRole('button', { name: 'Resume northwind/Aurora-30B-Instruct' }).click();
  await expect(page.getByTestId('job-queued')).toHaveCount(3);
  await page.getByRole('button', { name: 'Retry meridian-ai/Solstice-70B' }).click();
  await expect(page.getByTestId('job-failed')).toHaveCount(0);
});

test('cancel asks first; Escape keeps the download', async ({ page }) => {
  await open(page, '#/downloads');
  const cancel = page.getByRole('button', { name: 'Cancel northwind/Aurora-30B-Instruct' });
  await cancel.click();
  const dialog = page.getByRole('alertdialog', { name: 'Cancel this download?' });
  await expect(dialog).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(dialog).toBeHidden();
  await expect(cancel).toBeFocused();
  await cancel.click();
  await dialog.getByRole('button', { name: 'Cancel download' }).click();
  await expect(page.getByTestId('job-hero')).toHaveCount(0);
  await expect(page.getByTestId('job-cancelled')).toHaveCount(2);
  await expect(page.getByRole('heading', { level: 1 })).toBeFocused();
});

test('a failed job is explained and can be removed', async ({ page }) => {
  await open(page, '#/downloads');
  const failed = page.getByTestId('job-failed');
  await expect(failed).toContainText('Hugging Face refused access');
  await expect(failed).toContainText('Access to model meridian-ai/Solstice-70B is restricted.');
  await failed.getByRole('button', { name: /^Remove/ }).click();
  await expect(page.getByRole('alertdialog')).toContainText('Finished model files stay on the server.');
  await page.getByRole('alertdialog').getByRole('button', { name: 'Remove' }).click();
  await expect(failed).toHaveCount(0);
});

test('a damaged file has its own text', async ({ page }) => {
  await open(page, '#/downloads', 'hash-mismatch');
  await expect(page.getByTestId('job-failed')).toContainText('A file was damaged');
});

for (const [scenario, title] of [
  ['waiting-storage', 'Waiting for storage'],
  ['waiting-stalled', 'Storage is not responding'],
  ['waiting-hf', 'Hugging Face asked us to slow down'],
  ['waiting-network', 'Connection problem'],
] as const) {
  test(`wait reason: ${scenario}`, async ({ page }) => {
    await open(page, '#/downloads', scenario);
    await expect(page.getByTestId('job-hero')).toContainText(title);
  });
}

test('storage that drops is announced and shown', async ({ page }) => {
  await open(page, '#/downloads', 'storage-drop', false);
  await expect(page.getByText('The download folder is not reachable', { exact: true })).toBeVisible();
  await expect(page.getByTestId('storage-pill')).toContainText('Offline');
  await expect(page.getByTestId('job-hero')).toContainText('Waiting for storage');
});

test('completion is announced and the job moves to the library', async ({ page }) => {
  await open(page, '#/downloads', 'complete', false);
  await expect(page.getByTestId('announcer')).toHaveText('northwind/Aurora-30B-Instruct is downloaded.', { timeout: 20_000 });
  await expect(page.getByTestId('announcer')).toHaveAttribute('aria-live', 'polite');
  await page.getByRole('link', { name: 'View library' }).click();
  await expect(page.getByTestId('library').getByRole('listitem').first()).toContainText('Aurora-30B');
});

test('file list of a row, and its error', async ({ page }) => {
  await open(page, '#/downloads');
  await page.getByTestId('job-paused').getByRole('button', { name: '4 files' }).click();
  await expect(page.getByTestId('job-paused').getByTestId('job-files')).toContainText('Q4_K_M.gguf');
  await open(page, '#/downloads', 'files-fail');
  await expect(page.getByText('The file list did not load.')).toBeVisible();
});

test('an action that came too late is explained', async ({ page }) => {
  await open(page, '#/downloads', 'race');
  await page.getByRole('button', { name: 'Pause northwind/Aurora-30B-Instruct' }).click();
  await expect(page.getByText('The download has changed', { exact: true })).toBeVisible();
});

test('loading, empty, first run and lost connection', async ({ page }) => {
  await open(page, '#/downloads', 'slow');
  await expect(page.getByTestId('skeletons')).toBeVisible();
  await open(page, '#/downloads', 'empty');
  await expect(page.getByRole('heading', { name: 'Nothing is downloading' })).toBeVisible();
  await open(page, '#/downloads', 'first-run');
  await expect(page.getByRole('heading', { name: 'Set up your download folder' })).toBeVisible();
  await open(page, '#/downloads', 'lost');
  await expect(page.getByText('No connection to the server')).toBeVisible();
  await expect(page.getByTestId('job-hero')).toBeVisible();
  await page.evaluate(() => (window as never as { __mock: { restore(): void } }).__mock.restore());
  await expect(page.getByText('No connection to the server')).toBeHidden({ timeout: 20_000 });
});

test('without a stream the list still loads', async ({ page }) => {
  await open(page, '#/downloads', 'stream-down');
  await expect(page.getByTestId('job-hero')).toBeVisible();
});

test('many jobs', async ({ page }) => {
  await open(page, '#/downloads', 'many');
  await expect(page.getByTestId('job-queued')).toHaveCount(36);
});
