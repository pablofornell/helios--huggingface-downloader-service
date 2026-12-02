import type { Page } from '@playwright/test';
import { emulateVisibility, setVisible } from '../e2e/visibility';
import { expect, hero, login, test } from './fixtures';

const MODEL = 'acme/slow';
const TABS = 8;
const lost = 'No connection to the server';

/** The event streams that this tab holds now. Requests that ended do not count. */
function countStreams(page: Page): { open: number; opened: number } {
  const count = { open: 0, opened: 0 };
  const isStream = (url: string) => new URL(url).pathname === '/api/events';
  page.on('request', (request) => {
    if (!isStream(request.url())) return;
    count.open += 1;
    count.opened += 1;
  });
  const end = (request: { url(): string }) => {
    if (isStream(request.url())) count.open -= 1;
  };
  page.on('requestfinished', end);
  page.on('requestfailed', end);
  return count;
}

const answers = (page: Page) =>
  page.evaluate(async () => (await fetch('/api/jobs', { signal: AbortSignal.timeout(4000) })).status);

// Eight tabs of one browser share six connections to the server. See e2e/visibility.ts for how a tab is hidden.
test('eight tabs: only the visible one has a stream, and every tab still works', async ({ context, page, hgds }) => {
  test.setTimeout(120_000);
  const { server, hub } = hgds;
  const call = await hgds.ready();
  hub.add(MODEL, { 'model.safetensors': 4_000_000 });
  hub.speed = 100_000;
  await emulateVisibility(context);
  await page.goto(`${server.url}/#/downloads`);
  await login(page);
  await expect(page.getByRole('heading', { name: 'Nothing is downloading' })).toBeVisible();

  // Seven more in the background, as with a middle click.
  const tabs = [page];
  const streams = [{ open: 1, opened: 1 }];
  for (let i = 1; i < TABS; i += 1) {
    const tab = await context.newPage();
    streams.push(countStreams(tab));
    await tab.goto(`${server.url}/?background#/downloads`);
    await expect(tab.getByRole('link', { name: 'Library', exact: true }).first()).toBeVisible();
    tabs.push(tab);
  }
  for (const tab of tabs) expect(await answers(tab)).toBe(200);
  expect(streams.slice(1).map((count) => count.opened)).toEqual(Array(TABS - 1).fill(0));
  await expect(hero(page)).toHaveCount(0);

  // The job starts while seven tabs are hidden. Then the user looks at each of them in turn.
  await call('POST', '/jobs', { model_id: MODEL });
  await expect(hero(page)).toBeVisible();
  for (let i = 1; i < TABS; i += 1) {
    await setVisible(tabs[i - 1]!, false);
    await setVisible(tabs[i]!, true);
    await expect(hero(tabs[i]!)).toBeVisible();
    await expect(tabs[i]!.getByText(lost)).toBeHidden();
    // Longer than the five seconds after which a hidden tab closes its stream.
    if (i >= 4) await expect.poll(() => streams.filter((count) => count.open > 0).length, { timeout: 12_000 }).toBeLessThanOrEqual(2);
  }
  await expect.poll(() => streams.slice(1).map((count) => count.open), { timeout: 12_000 }).toEqual([0, 0, 0, 0, 0, 0, 1]);
  for (const tab of tabs) expect(await answers(tab)).toBe(200);

  // A tab that was hidden while the job changed shows the new state when it is back, without a false alarm.
  const first = tabs[0]!;
  const last = tabs[TABS - 1]!;
  await last.getByRole('button', { name: `Pause ${MODEL}` }).click();
  await expect(last.getByTestId('job-paused')).toBeVisible();
  await expect(first.getByTestId('job-paused')).toHaveCount(0);
  let alarms = 0;
  await first.exposeFunction('sawAlarm', () => (alarms += 1));
  await first.evaluate((text) => {
    new MutationObserver(() => {
      if (document.body.textContent?.includes(text)) void (window as never as { sawAlarm(): void }).sawAlarm();
    }).observe(document.body, { childList: true, subtree: true, characterData: true });
  }, lost);
  await setVisible(last, false);
  await setVisible(first, true);
  await expect(first.getByTestId('job-paused')).toBeVisible();
  await first.waitForTimeout(3000);
  expect(alarms).toBe(0);
});
