import { expect, test } from '@playwright/test';
import { AURORA, mock, open } from './helpers';
import { emulateVisibility, setVisible } from './visibility';

const lost = 'No connection to the server';

test.beforeEach(async ({ page }) => {
  await emulateVisibility(page);
  await page.clock.install();
});

test('a hidden tab gives its stream back, and a shown tab has the new list', async ({ page }) => {
  await open(page, '#/downloads');
  await expect(page.getByTestId('job-hero')).toBeVisible();
  await expect(page).toHaveTitle(/^\d+% · Downloads/);
  expect(await mock(page, (world) => world.streams())).toEqual({ open: 1, opened: 1 });

  // A short look elsewhere changes nothing.
  await setVisible(page, false);
  await page.clock.runFor(3000);
  await setVisible(page, true);
  await page.clock.runFor(10_000);
  expect(await mock(page, (world) => world.streams())).toEqual({ open: 1, opened: 1 });

  await setVisible(page, false);
  await page.clock.runFor(4000);
  expect((await mock(page, (world) => world.streams())).open).toBe(1);
  await page.clock.runFor(1500);
  expect((await mock(page, (world) => world.streams())).open).toBe(0);
  // An old percentage in the tab would be wrong.
  await expect(page).toHaveTitle('Downloads · HGDS');
  await mock(page, (world) => world.change('northwind/Aurora-30B-Instruct', { state: 'done' }));
  await page.clock.runFor(120_000);
  expect((await mock(page, (world) => world.streams())).opened).toBe(1);
  await expect(page.getByText(lost)).toBeHidden();

  await setVisible(page, true);
  await page.clock.runFor(500);
  await expect(page.getByTestId('job-hero')).toHaveCount(0);
  await expect(page.getByTestId('announcer')).toHaveText('northwind/Aurora-30B-Instruct is downloaded.');
  await page.clock.runFor(10_000);
  await expect(page.getByText(lost)).toBeHidden();
  expect(await mock(page, (world) => world.streams())).toEqual({ open: 1, opened: 2 });
});

test('a tab that opens in the background has no stream until it is shown', async ({ page }) => {
  await page.goto('/?scenario=default&freeze=1&background#/downloads');
  // The app runs and is signed in. Only the live data is missing.
  await expect(page.getByTestId('skeletons')).toBeVisible();
  await page.clock.runFor(20_000);
  await expect(page.getByTestId('skeletons')).toBeVisible();
  expect((await mock(page, (world) => world.streams())).opened).toBe(0);
  await setVisible(page, true);
  await page.clock.runFor(500);
  await expect(page.getByTestId('job-hero')).toBeVisible();
  await expect(page.getByText(lost)).toBeHidden();
});

test('an outage that was on screen does not stay on screen after hiding', async ({ page }) => {
  await open(page, '#/downloads');
  await expect(page.getByTestId('job-hero')).toBeVisible();
  await mock(page, (world) => world.drop());
  await page.clock.runFor(3000);
  await expect(page.getByText(lost)).toBeVisible();
  await setVisible(page, false);
  await page.clock.runFor(30_000);
  await mock(page, (world) => world.restore());
  await setVisible(page, true);
  await page.clock.runFor(200);
  await expect(page.getByText(lost)).toBeHidden();
  await page.clock.runFor(5000);
  await expect(page.getByText(lost)).toBeHidden();
  await expect(page.getByTestId('job-hero')).toBeVisible();
});

test('a tab that is shown again while the server is silent soon says so', async ({ page }) => {
  await open(page, '#/downloads');
  await expect(page.getByTestId('job-hero')).toBeVisible();
  await setVisible(page, false);
  await page.clock.runFor(8000);
  await mock(page, (world) => world.silence(true));
  await setVisible(page, true);
  await page.clock.runFor(4000);
  await expect(page.getByText(lost)).toBeHidden();
  await page.clock.runFor(1500);
  await expect(page.getByText(lost)).toBeVisible();
});

test('a server that says nothing for 40 seconds is offline, and the page reconnects', async ({ page }) => {
  await open(page, '#/downloads');
  await expect(page.getByTestId('job-hero')).toBeVisible();
  // Pings keep a quiet stream alive.
  await page.clock.runFor(120_000);
  await expect(page.getByText(lost)).toBeHidden();
  expect((await mock(page, (world) => world.streams())).opened).toBe(1);

  await mock(page, (world) => world.silence(true));
  await page.clock.runFor(20_000);
  await expect(page.getByText(lost)).toBeHidden();
  await page.clock.runFor(26_000);
  await expect(page.getByText(lost)).toBeVisible();
  expect((await mock(page, (world) => world.streams())).opened).toBe(2);
  // The new connection opens but says nothing either, so this is still not "connected".
  await page.clock.runFor(10_000);
  await expect(page.getByText(lost)).toBeVisible();
  await mock(page, (world) => world.silence(false));
  await page.clock.runFor(60_000);
  await expect(page.getByText(lost)).toBeHidden();
});

test('requests end by themselves: quick ones after 15 s, work on the server later', async ({ page }) => {
  await open(page, '#/downloads');
  await expect(page.getByTestId('job-hero')).toBeVisible();
  await mock(page, (world) => world.hang('/jobs/job-3/pause'));
  await page.getByRole('button', { name: 'Pause northwind/Aurora-30B-Instruct' }).click();
  await page.clock.runFor(14_000);
  await expect(page.getByText('The server took too long', { exact: true })).toBeHidden();
  await page.clock.runFor(2000);
  await expect(page.getByText('The server took too long', { exact: true })).toBeVisible();

  await open(page, AURORA, 'empty');
  await expect(page.getByTestId('file-table')).toBeVisible();
  await mock(page, (world) => world.hang('/jobs'));
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  await page.clock.runFor(60_000);
  await expect(page.getByTestId('download-bar').getByRole('alert')).toHaveCount(0);
  await page.clock.runFor(31_000);
  await expect(page.getByTestId('download-bar').getByRole('alert')).toContainText('The server took too long');

  await open(page, '#/settings');
  await mock(page, (world) => world.hang('/storage/test'));
  await page.getByLabel('Folder path').fill('/mnt/models');
  await page.getByRole('button', { name: 'Test', exact: true }).click();
  await page.clock.runFor(40_000);
  await expect(page.getByRole('button', { name: 'Testing' })).toBeVisible();
  await page.clock.runFor(21_000);
  await expect(page.locator('#path-problem')).toContainText('The server took too long');

  // A model page that the user leaves is not an error.
  await open(page, '#/', 'default');
  await expect(page.getByTestId('models')).toBeVisible();
  await mock(page, (world) => world.hang('/model'));
  await page.goto('/?scenario=default&freeze=1#/model/northwind/Aurora-30B-Instruct');
  await page.evaluate(() => (location.hash = '#/library'));
  await page.clock.runFor(100_000);
  await expect(page.getByText('The server took too long')).toHaveCount(0);
});
