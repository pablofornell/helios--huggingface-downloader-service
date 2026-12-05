import { expect, test, type Page } from '@playwright/test';
import { mock, open } from './helpers';

test('shows speed, progress, files and time left', async ({ page }) => {
  await open(page, '#/downloads');
  const hero = page.getByTestId('job-hero');
  await expect(page.getByTestId('total-speed')).toHaveText('94.3 MB/s');
  await expect(hero).toContainText('8 min left');
  await expect(hero.getByRole('progressbar', { name: 'Progress of northwind/Aurora-30B-Instruct' })).toHaveAttribute('aria-valuenow', /\d+/);
  await expect(hero.getByTestId('job-files').getByRole('listitem')).toHaveCount(6);
  await hero.getByRole('button', { name: 'Show all 27 files' }).click();
  await expect(hero.getByTestId('job-files').getByRole('listitem')).toHaveCount(27);
  // The clicked button is gone, so the focus goes to the one that is left.
  await expect(hero.getByRole('button', { name: 'Show fewer files' })).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(hero.getByTestId('job-files').getByRole('listitem')).toHaveCount(6);
  await expect(hero.getByRole('button', { name: 'Show all 27 files' })).toBeFocused();
  await expect(hero.getByRole('button', { name: 'Show all 27 files' })).toBeInViewport();
  await expect(page).toHaveTitle(/^\d+% · Downloads · HGDS$/);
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
  await expect(page.getByRole('alertdialog')).toContainText('Finished files stay on the server.');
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

test('a file that is checked shows how far the check is', async ({ page }) => {
  await open(page, '#/downloads');
  const files = page.getByTestId('job-hero').getByTestId('job-files');
  // Without the progress of the check: as before.
  await expect(files).toContainText(/Checking(?!,)/);
  await expect(files.getByRole('progressbar', { name: /^Check of / })).toHaveCount(0);
  await open(page, '#/downloads', 'checking');
  await expect(files).toContainText('Checking, 37%');
  await expect(files.getByRole('progressbar', { name: /^Check of / })).toHaveAttribute('aria-valuenow', '37');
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

test('a queued job that waits names the cause, not its place in line', async ({ page }) => {
  await open(page, '#/downloads', 'queue-waits');
  const job = page.getByRole('article', { name: 'northwind/Aurora-30B-Instruct' });
  await expect(job.getByTestId('job-state')).toHaveText('Waiting for storage');
  await expect(page.getByText('Next in line')).toHaveCount(0);
  await expect(page.getByRole('article', { name: 'tessera/any2any-omni-7b' }).getByTestId('job-state')).toHaveText('Number 2 in line');
  await open(page, '#/model/northwind/Aurora-30B-Instruct', 'queue-waits');
  await expect(page.getByRole('link', { name: /already in Downloads/ })).toContainText('Waiting for storage, 4');
});

test('the keyboard focus stays with a job after Pause, Resume and Retry', async ({ page }) => {
  await open(page, '#/downloads');
  const button = (action: string, model = 'northwind/Aurora-30B-Instruct') => page.getByRole('button', { name: `${action} ${model}` });
  await button('Pause').focus();
  await page.keyboard.press('Enter');
  await expect(button('Resume')).toBeFocused();
  // The event can come before the answer. Until then the button does nothing.
  await expect(button('Resume')).toHaveAttribute('aria-disabled', 'false');
  await page.keyboard.press('Enter');
  await expect(button('Pause')).toBeFocused();
  // The queue starts the job by itself: other buttons again, in another section.
  await mock(page, (world) => world.change('northwind/Aurora-30B-Instruct', { state: 'running' }, true));
  await expect(page.getByTestId('job-hero')).toBeVisible();
  await expect(button('Pause')).toBeFocused();
  await button('Retry', 'meridian-ai/Solstice-70B').focus();
  await page.keyboard.press('Enter');
  await expect(button('Pause', 'meridian-ai/Solstice-70B')).toBeFocused();
  await expect(button('Pause', 'meridian-ai/Solstice-70B')).toBeInViewport();
  // Done: the job leaves this page.
  await mock(page, (world) => world.change('meridian-ai/Solstice-70B', { state: 'done' }, true));
  await expect(page.getByRole('heading', { level: 1 })).toBeFocused();
});

test('a focus that the user moved elsewhere stays there', async ({ page }) => {
  await open(page, '#/downloads');
  await page.getByRole('button', { name: 'Pause northwind/Aurora-30B-Instruct' }).focus();
  const link = page.getByRole('link', { name: 'Library', exact: true }).first();
  await link.focus();
  await mock(page, (world) => world.change('northwind/Aurora-30B-Instruct', { state: 'paused' }, true));
  await expect(page.getByTestId('job-paused')).toHaveCount(2);
  await expect(link).toBeFocused();
});

test.describe('the arc of the running download', () => {
  test.use({ timezoneId: 'Europe/Madrid' });
  const DAY = '2026-12-03T12:00:00+01:00';
  const NIGHT = '2026-12-03T23:00:00+01:00';
  const arc = (page: Page) => page.getByTestId('job-hero').getByRole('progressbar').first();
  const color = (page: Page) => arc(page).locator('svg > path').nth(1).evaluate((el) => getComputedStyle(el).stroke);

  test('has a sun by day, and a moon with its color at night', async ({ page }) => {
    await page.clock.setFixedTime(new Date(DAY));
    await open(page, '#/downloads');
    await expect(arc(page)).toHaveAttribute('data-sky', 'day');
    await expect(arc(page).locator('g.rays')).toHaveCount(1);
    await expect(arc(page).getByTestId('arc-moon')).toHaveCount(0);
    const day = await color(page);
    const value = await arc(page).getAttribute('aria-valuenow');
    await page.clock.setFixedTime(new Date(NIGHT));
    await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
    await expect(arc(page)).toHaveAttribute('data-sky', 'night');
    await expect(arc(page).getByTestId('arc-moon')).toBeVisible();
    await expect(arc(page).locator('g.rays')).toHaveCount(0);
    expect(await color(page)).not.toBe(day);
    // The place on the arc is still the progress.
    expect(await arc(page).getAttribute('aria-valuenow')).toBe(value);
  });

  test('a waiting download has a hollow moon at night', async ({ page }) => {
    await page.clock.setFixedTime(new Date(NIGHT));
    await open(page, '#/downloads', 'waiting-hf');
    await expect(arc(page).getByTestId('arc-moon')).toHaveAttribute('fill', 'var(--surface)');
  });
});
