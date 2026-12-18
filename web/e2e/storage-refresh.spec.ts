import { expect, test, type Page } from '@playwright/test';
import { mock, open } from './helpers';

const name = 'Refresh the free space';
const header = (page: Page) => page.getByRole('banner').getByRole('button', { name: /the free space$/ });
const inSettings = (page: Page) => page.getByRole('region', { name: 'Download folder' }).getByRole('button', { name: /the free space$/ });
const announcer = (page: Page) => page.getByTestId('announcer');
const asked = async (page: Page) => (await mock(page, (world) => world.requests)).filter((item) => item.path === '/storage/refresh').length;

test('after a delete the refresh shows the new free space', async ({ page }) => {
  await open(page, '#/library');
  const pill = page.getByTestId('storage-pill');
  await page.getByRole('button', { name: 'Delete fjord/rerank-fjord-m and its files' }).click();
  await page.getByRole('button', { name: 'Delete files' }).click();
  await expect(announcer(page)).toContainText('14 files deleted');
  await expect(pill).toContainText('1.24 TB');
  await header(page).click();
  await expect(pill).toContainText('1.26 TB');
  await expect(announcer(page)).toHaveText('Free space: 1.26 TB of 4.00 TB.');
});

test('both buttons show the same work, nothing moves, and a second click does nothing', async ({ page }) => {
  await open(page, '#/settings');
  await mock(page, (world) => world.work('POST /storage/refresh'));
  await expect(header(page)).toHaveAccessibleName(name);
  await expect(inSettings(page)).toHaveAccessibleName(name);
  const places = () => Promise.all([header(page).boundingBox(), inSettings(page).boundingBox(), page.getByTestId('storage-pill').boundingBox()]);
  const before = await places();
  await inSettings(page).focus();
  await page.keyboard.press('Enter');
  for (const button of [header(page), inSettings(page)]) {
    await expect(button).toHaveAccessibleName('Measuring the free space');
    await expect(button).toHaveAttribute('aria-disabled', 'true');
  }
  await expect(inSettings(page)).toBeFocused();
  expect(await places()).toEqual(before);
  await page.keyboard.press('Enter');
  await header(page).click({ force: true });
  await mock(page, (world) => world.finish('POST /storage/refresh'));
  await expect(inSettings(page)).toHaveAccessibleName(name);
  await expect(header(page)).toHaveAttribute('aria-disabled', 'false');
  await expect(announcer(page)).toHaveText('Free space: 1.24 TB of 4.00 TB.');
  expect(await places()).toEqual(before);
  expect(await asked(page)).toBe(1);
});

test('an error is shown, and it can run again', async ({ page }) => {
  await open(page, '#/settings', 'refresh-fail');
  await header(page).click();
  await expect(announcer(page)).toContainText('The free space was not refreshed. The server had an error.');
  await expect(page.getByTestId('storage-pill')).toContainText('1.24 TB');
  await mock(page, (world) => world.fail('refresh', false));
  await inSettings(page).click();
  await expect(announcer(page)).toContainText('Free space: 1.24 TB');
});

test('a share that does not respond is told, not shown as an error', async ({ page }) => {
  await open(page, '#/settings', 'stalled');
  await header(page).click();
  await expect(announcer(page)).toHaveText('Storage: Not responding.');
  await expect(page.getByRole('region', { name: 'Notifications' })).toBeEmpty();
});

test('a slow share has 60 seconds, and then the button works again', async ({ page }) => {
  await page.clock.install();
  await open(page, '#/settings');
  await mock(page, (world) => world.work('POST /storage/refresh'));
  await header(page).click();
  await page.clock.runFor(40_000);
  await expect(header(page)).toHaveAccessibleName('Measuring the free space');
  await page.clock.runFor(21_000);
  await expect(announcer(page)).toContainText('The free space was not refreshed. The server took too long.');
  await expect(header(page)).toHaveAccessibleName(name);
});

test('newer news about the storage wins over the answer', async ({ page }) => {
  await open(page, '#/settings');
  const pill = page.getByTestId('storage-pill');
  await expect(pill).toContainText('1.24 TB');
  // The answer is on its way while an event says that the share is gone.
  await page.evaluate(() => {
    const real = window.fetch;
    window.fetch = async (input, init) => {
      const answer = await real(input, init);
      if (!String(input).endsWith('/storage/refresh')) return answer;
      const old = { ...((await answer.json()) as object), free_bytes: 9e12 };
      return new Response(JSON.stringify(old), { headers: { 'Content-Type': 'application/json' } });
    };
  });
  await mock(page, (world) => world.hold('POST /storage/refresh'));
  await header(page).click();
  await expect.poll(() => mock(page, (world) => world.held('POST /storage/refresh'))).toBe(1);
  // Setting the folder again sends a `storage` event.
  await page.evaluate(() => fetch('/api/settings', { method: 'PUT', body: JSON.stringify({ download_path: '/mnt/models' }) }));
  await mock(page, (world) => world.release('POST /storage/refresh'));
  await expect(announcer(page)).toContainText('Free space: 1.24 TB');
  await expect(pill).toContainText('1.24 TB');
});

test('news about a running download does not hide the answer', async ({ page }) => {
  await open(page, '#/library');
  await expect(page.getByTestId('storage-pill')).toContainText('1.24 TB');
  await page.evaluate(() => {
    const real = window.fetch;
    window.fetch = async (input, init) => {
      const answer = await real(input, init);
      if (!String(input).endsWith('/storage/refresh')) return answer;
      const fresh = { ...((await answer.json()) as object), free_bytes: 2e12 };
      return new Response(JSON.stringify(fresh), { headers: { 'Content-Type': 'application/json' } });
    };
  });
  await mock(page, (world) => world.hold('POST /storage/refresh'));
  await header(page).click();
  await expect.poll(() => mock(page, (world) => world.held('POST /storage/refresh'))).toBe(1);
  await mock(page, (world) => world.change('northwind/Aurora-30B-Instruct', { done_bytes: 1 }, true));
  await mock(page, (world) => world.release('POST /storage/refresh'));
  await expect(page.getByTestId('storage-pill')).toContainText('2.00 TB');
});

test('without a folder there is nothing to measure', async ({ page }) => {
  await open(page, '#/settings', 'first-run');
  await expect(page.getByTestId('storage-pill')).toContainText('Set up');
  await expect(page.getByRole('button', { name })).toHaveCount(0);
});

test('the header has the button where there is room, the settings always have it', async ({ page }) => {
  for (const [width, shown] of [[360, false], [1023, false], [1024, true], [1440, true]] as const) {
    await page.setViewportSize({ width, height: 800 });
    await open(page, '#/settings');
    await expect(inSettings(page)).toBeVisible();
    await expect(header(page)).toHaveCount(shown ? 1 : 0);
  }
});
