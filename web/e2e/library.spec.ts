import { expect, test, type Page } from '@playwright/test';
import type { Job } from '../src/lib/api/types';
import {
  activeFilters,
  filterJobs,
  inAge,
  inSize,
  libraryParams,
  matchesText,
  NO_FILTERS,
  ownerCounts,
  ownerOf,
  readLibraryQuery,
  sortJobs,
} from '../src/lib/library';
import { open, overflow } from './helpers';

const rows = (page: Page) => page.getByTestId('library').getByRole('listitem');
const names = (page: Page) => rows(page).locator('h2 a').allTextContents();
const hash = (page: Page) => new URL(page.url()).hash;
/** The pill of a filter menu: its name is "Label: value". */
const menu = (page: Page, label: string) => page.getByRole('button', { name: new RegExp(`^${label}: `) });
async function pick(page: Page, label: string, option: string | RegExp) {
  await menu(page, label).click();
  await page.getByRole('listbox', { name: label }).getByRole('option', { name: option, exact: typeof option === 'string' }).click();
  await expect(page.getByRole('listbox')).toHaveCount(0);
}

test('lists, filters and copies the path', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await open(page, '#/library');
  await expect(rows(page)).toHaveCount(5);
  await page.getByLabel('Filter by name').fill('whisper');
  await expect(rows(page)).toHaveCount(1);
  await page.getByRole('button', { name: 'Copy path of openvoice/whisper-grande-v3' }).click();
  await expect(page.getByTestId('announcer')).toHaveText('Copied');
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe('/mnt/models/openvoice/whisper-grande-v3');
  await page.getByLabel('Filter by name').fill('zzz');
  await expect(page.getByRole('heading', { name: 'No downloads match' })).toBeVisible();
});

test('remove says that the files stay', async ({ page }) => {
  await open(page, '#/library');
  await page.getByRole('button', { name: 'Remove fjord/rerank-fjord-m from history' }).click();
  const dialog = page.getByRole('alertdialog');
  await expect(dialog).toContainText('The files stay on the server');
  await expect(dialog).toContainText('/mnt/models/fjord/rerank-fjord-m');
  await dialog.getByRole('button', { name: 'Remove from history' }).click();
  await expect(rows(page)).toHaveCount(4);
  await expect(page.getByText('The files are still on the server.')).toHaveCount(1);
});

test('empty, loading and lost', async ({ page }) => {
  await open(page, '#/library', 'empty');
  await expect(page.getByRole('heading', { name: 'Your library is empty' })).toBeVisible();
  await expect(page.getByTestId('library-filters')).toHaveCount(0);
  await open(page, '#/library', 'slow');
  await expect(page.getByTestId('skeletons')).toBeVisible();
  await open(page, '#/library', 'lost');
  await expect(page.getByText('No connection to the server')).toBeVisible();
});

test('downloads into the same folder count as one model, and shared files once', async ({ page }) => {
  await open(page, '#/library', 'twice');
  await expect(rows(page)).toHaveCount(4);
  // Orion: Q4_K_M 4.92 GB (twice, counted once) and Q8_0 8.54 GB in one folder. Fjord: 16.8 GB.
  await expect(page.locator('main h1 + p')).toHaveText('2 models, 30.2 GB');
});

/* ------------------------------------------------------------ filters, in the page */

// The `preview` scenario: 3 datasets (2 with Parquet files) and 5 models, 8 in all.
test.describe('filters', () => {
  test.beforeEach(async ({ page }) => {
    await open(page, '#/library', 'preview');
    await expect(rows(page)).toHaveCount(8);
  });

  test('the words match the name, the owner, the folder, the revision and the commit', async ({ page }) => {
    const box = page.getByLabel('Filter by name');
    await box.fill('northwind');
    await expect(rows(page)).toHaveCount(1);
    await box.fill('datasets/marketlab');
    await expect(rows(page)).toHaveCount(1);
    await box.fill('main');
    await expect(rows(page)).toHaveCount(8);
    // Several words: each must match.
    await box.fill('mnt fjord');
    await expect(rows(page)).toHaveCount(1);
    await box.fill('');
    const commit = (await rows(page).nth(3).locator('[title*="@"]').getAttribute('title'))!.split('@')[1]!;
    await box.fill(commit.slice(0, 7));
    await expect(rows(page)).toHaveCount(1);
    await expect(page.getByRole('status').filter({ hasText: 'Showing' })).toHaveText('Showing 1 of 8');
    await expect.poll(() => hash(page)).toBe(`#/library?q=${commit.slice(0, 7)}`);
  });

  test('kind, with counts that follow the other filters', async ({ page }) => {
    await expect(page.getByRole('radio', { name: 'All 8' })).toBeChecked();
    await expect(page.getByRole('radio', { name: 'Models 5' })).toBeVisible();
    await page.getByRole('radio', { name: 'Datasets 3' }).check();
    await expect(rows(page)).toHaveCount(3);
    await expect(page.getByTestId('library').getByTestId('kind-tag')).toHaveCount(3);
    await expect.poll(() => hash(page)).toBe('#/library?kind=dataset');
    await page.getByRole('button', { name: 'Data preview' }).click();
    await expect(page.getByRole('radio', { name: 'Datasets 2' })).toBeChecked();
    await expect(page.getByRole('radio', { name: 'Models 0' })).toBeVisible();
    await page.getByRole('radio', { name: 'Models 0' }).check();
    await expect(page.getByTestId('no-match')).toBeVisible();
  });

  test('owner', async ({ page }) => {
    await expect(menu(page, 'Owner')).toHaveAccessibleName('Owner: Any');
    await menu(page, 'Owner').click();
    const options = page.getByRole('listbox', { name: 'Owner' }).getByRole('option');
    await expect(options).toHaveCount(8);
    await expect(options.first()).toHaveAccessibleName('Any owner');
    await expect(options.first()).toHaveAttribute('aria-selected', 'true');
    await expect(options.nth(1)).toHaveText(/^\s*brightwater\s*1$/);
    await options.filter({ hasText: 'marketlab' }).click();
    await expect(menu(page, 'Owner')).toHaveAccessibleName('Owner: marketlab');
    await expect(rows(page)).toHaveCount(1);
    await expect(rows(page)).toContainText('ticks-by-day');
    await expect.poll(() => hash(page)).toBe('#/library?owner=marketlab');
  });

  test('has a data preview', async ({ page }) => {
    const toggle = page.getByRole('button', { name: 'Data preview' });
    await expect(toggle).toHaveAttribute('aria-pressed', 'false');
    await toggle.click();
    await expect(toggle).toHaveAttribute('aria-pressed', 'true');
    expect(await names(page)).toEqual(['northwind/instruct-mix-2', 'marketlab/ticks-by-day']);
    await expect(rows(page).getByRole('link', { name: /^Preview data of/ })).toHaveCount(2);
    await expect.poll(() => hash(page)).toBe('#/library?preview=1');
  });

  test('finished', async ({ page }) => {
    await pick(page, 'Finished', 'Past 7 days');
    // brightwater/tts-tidal-1 finished almost 10 days ago.
    await expect(rows(page)).toHaveCount(7);
    await expect(rows(page).filter({ hasText: 'tts-tidal-1' })).toHaveCount(0);
    await pick(page, 'Finished', 'Past 30 days');
    await expect(rows(page)).toHaveCount(8);
    await pick(page, 'Finished', 'Past year');
    await expect(rows(page)).toHaveCount(8);
    await expect.poll(() => hash(page)).toBe('#/library?age=1y');
  });

  test('size', async ({ page }) => {
    await pick(page, 'Size', 'Under 1 GB');
    expect(await names(page)).toEqual(['quiz-mini']);
    await pick(page, 'Size', '1–10 GB');
    expect(await names(page)).toEqual(['marketlab/ticks-by-day']);
    await pick(page, 'Size', '10–100 GB');
    await expect(rows(page)).toHaveCount(6);
    await pick(page, 'Size', 'Over 100 GB');
    await expect(page.getByRole('heading', { name: 'No downloads match' })).toBeVisible();
    await expect.poll(() => hash(page)).toBe('#/library?size=gt100');
  });

  test('sort', async ({ page }) => {
    expect((await names(page))[0]).toBe('northwind/instruct-mix-2');
    await pick(page, 'Sort', 'Oldest first');
    expect((await names(page))[0]).toBe('brightwater/tts-tidal-1');
    await pick(page, 'Sort', 'Name A–Z');
    const byName = await names(page);
    expect(byName[0]).toBe('brightwater/tts-tidal-1');
    expect(byName.at(-1)).toBe('quiz-mini');
    await pick(page, 'Sort', 'Largest first');
    expect((await names(page))[0]).toBe('northwind/instruct-mix-2');
    await pick(page, 'Sort', 'Smallest first');
    expect(await names(page)).toEqual(expect.arrayContaining(['quiz-mini']));
    expect((await names(page))[0]).toBe('quiz-mini');
    expect((await names(page))[1]).toBe('marketlab/ticks-by-day');
    await expect.poll(() => hash(page)).toBe('#/library?sort=smallest');
    // The sort hides nothing, so it is no filter to reset.
    await expect(page.getByRole('button', { name: 'Reset filters' })).toBeHidden();
  });

  test('reset clears every filter, keeps the sort, and returns to the box', async ({ page }) => {
    await page.getByLabel('Filter by name').fill('a');
    await page.getByRole('radio', { name: /^Datasets/ }).check();
    await pick(page, 'Size', '10–100 GB');
    await pick(page, 'Sort', 'Name A–Z');
    await expect(rows(page)).toHaveCount(1);
    await page.getByRole('button', { name: 'Reset filters' }).click();
    await expect(rows(page)).toHaveCount(8);
    await expect(page.getByLabel('Filter by name')).toBeFocused();
    await expect(page.getByLabel('Filter by name')).toHaveValue('');
    await expect(page.getByRole('radio', { name: /^All/ })).toBeChecked();
    await expect(page.getByRole('status').filter({ hasText: 'Showing' })).toHaveText('Showing all 8');
    await expect.poll(() => hash(page)).toBe('#/library?sort=name');
    await expect(page.getByRole('button', { name: 'Reset filters' })).toBeHidden();
  });

  test('no match shows a way back', async ({ page }) => {
    await pick(page, 'Owner', /^fjord/);
    await page.getByRole('button', { name: 'Data preview' }).click();
    const empty = page.getByTestId('no-match');
    await expect(empty.getByRole('heading', { name: 'No downloads match' })).toBeVisible();
    await expect(page.getByTestId('library')).toHaveCount(0);
    await expect(page.getByRole('status').filter({ hasText: 'Showing' })).toHaveText('Showing 0 of 8');
    await empty.getByRole('button', { name: 'Reset filters' }).click();
    await expect(rows(page)).toHaveCount(8);
    await expect(menu(page, 'Owner')).toHaveAccessibleName('Owner: Any');
  });

  test('the filters stay through other pages, Back and a reload', async ({ page }) => {
    await page.getByRole('radio', { name: /^Datasets/ }).check();
    await page.getByRole('button', { name: 'Data preview' }).click();
    await page.getByLabel('Filter by name').fill('mix');
    await expect.poll(() => hash(page)).toBe('#/library?q=mix&kind=dataset&preview=1');
    await expect(rows(page)).toHaveCount(1);

    // The menu links to a plain #/library; the page brings the filters back.
    await page.getByRole('navigation', { name: 'Main' }).getByRole('link', { name: 'Downloads' }).click();
    await expect(page.getByRole('heading', { level: 1, name: 'Downloads' })).toBeVisible();
    await page.getByRole('navigation', { name: 'Main' }).getByRole('link', { name: 'Library' }).click();
    await expect.poll(() => hash(page)).toBe('#/library?q=mix&kind=dataset&preview=1');
    await expect(rows(page)).toHaveCount(1);
    await expect(page.getByLabel('Filter by name')).toHaveValue('mix');
    await expect(page.getByRole('radio', { name: /^Datasets/ })).toBeChecked();

    // Into the data preview and Back.
    await page.getByRole('link', { name: 'Preview data of northwind/instruct-mix-2 (dataset)' }).click();
    await expect(page).toHaveURL(/#\/library\/[^/]+\/data/);
    await page.goBack();
    await expect(rows(page)).toHaveCount(1);
    await expect(page.getByLabel('Filter by name')).toHaveValue('mix');

    await page.reload();
    await expect(rows(page)).toHaveCount(1);
    await expect(page.getByRole('button', { name: 'Data preview' })).toHaveAttribute('aria-pressed', 'true');

    // After a reset, the next visit starts plain.
    await page.getByRole('button', { name: 'Reset filters' }).click();
    await page.getByRole('navigation', { name: 'Main' }).getByRole('link', { name: 'Downloads' }).click();
    await page.getByRole('navigation', { name: 'Main' }).getByRole('link', { name: 'Library' }).click();
    await expect(rows(page)).toHaveCount(8);
    expect(hash(page)).toBe('#/library');
  });

  test('an address with filters opens them, and bad values are ignored', async ({ page }) => {
    await open(page, '#/library?owner=northwind&size=nonsense&sort=sideways', 'preview');
    await expect(rows(page)).toHaveCount(1);
    await expect(menu(page, 'Size')).toHaveAccessibleName('Size: Any');
    await expect(menu(page, 'Sort')).toHaveAccessibleName('Sort: Newest');
  });

  test('a menu works with the keyboard alone', async ({ page }) => {
    await menu(page, 'Size').focus();
    await page.keyboard.press('ArrowDown');
    const list = page.getByRole('listbox', { name: 'Size' });
    await expect(list).toBeFocused();
    // The slash shortcut leaves an open menu alone.
    await page.keyboard.press('/');
    await expect(list).toBeFocused();
    await page.keyboard.press('ArrowDown');
    await page.keyboard.press('ArrowDown');
    await expect(list).toHaveAttribute('aria-activedescendant', /-2$/);
    await page.keyboard.press('Enter');
    await expect(list).toHaveCount(0);
    await expect(menu(page, 'Size')).toBeFocused();
    await expect(menu(page, 'Size')).toHaveAccessibleName('Size: 1–10 GB');
    await expect(rows(page)).toHaveCount(1);
    // Escape closes without a change; letters jump; Tab leaves.
    await page.keyboard.press('Enter');
    await page.keyboard.press('End');
    await page.keyboard.press('Escape');
    await expect(menu(page, 'Size')).toHaveAccessibleName('Size: 1–10 GB');
    await expect(menu(page, 'Size')).toBeFocused();
    await page.keyboard.press('Space');
    await page.keyboard.type('o');
    await page.keyboard.press('Enter');
    await expect(menu(page, 'Size')).toHaveAccessibleName('Size: > 100 GB');
    await page.keyboard.press('Enter');
    await page.keyboard.press('Tab');
    await expect(page.getByRole('listbox')).toHaveCount(0);
  });

  test('the slash key goes to the box', async ({ page }) => {
    await page.locator('body').click({ position: { x: 5, y: 300 } });
    await page.keyboard.press('/');
    await expect(page.getByLabel('Filter by name')).toBeFocused();
    // In the box, a slash is just a character.
    await page.keyboard.type('a/b');
    await expect(page.getByLabel('Filter by name')).toHaveValue('a/b');
  });
});

test('a short list has no tools, unless a filter is in the address', async ({ page }) => {
  await open(page, '#/library', 'same-id');
  await expect(rows(page)).toHaveCount(1);
  await expect(page.getByTestId('library-filters')).toHaveCount(0);
  await open(page, '#/library?q=zzz', 'same-id');
  await expect(page.getByTestId('no-match')).toBeVisible();
  await page.getByTestId('no-match').getByRole('button', { name: 'Reset filters' }).click();
  await expect(rows(page)).toHaveCount(1);
  await expect(page.getByTestId('library-filters')).toHaveCount(0);
});

test('on a phone the filters fold behind one button', async ({ page }) => {
  await page.setViewportSize({ width: 360, height: 760 });
  await open(page, '#/library?owner=northwind', 'preview');
  const button = page.getByRole('button', { name: 'Filters, 1 active' });
  await expect(button).toHaveAttribute('aria-expanded', 'false');
  await expect(menu(page, 'Owner')).toBeHidden();
  await expect(page.getByLabel('Filter by name')).toBeVisible();
  await expect(page.getByRole('status').filter({ hasText: 'Showing' })).toHaveText('Showing 1 of 8');
  await button.click();
  await expect(button).toHaveAttribute('aria-expanded', 'true');
  await expect(menu(page, 'Owner')).toHaveAccessibleName('Owner: northwind');
  await page.getByRole('radio', { name: /^Datasets/ }).check();
  await expect(page.getByRole('button', { name: 'Filters, 2 active' })).toBeVisible();
  expect(await overflow(page)).toBeLessThanOrEqual(0);
});

test('choosing a filter moves nothing in the toolbar', async ({ page }) => {
  await open(page, '#/library', 'preview');
  const box = async () => {
    const all = page.getByTestId('library-filters').locator('button, input');
    return Promise.all((await all.all()).map((one) => one.boundingBox()));
  };
  const before = await box();
  await pick(page, 'Finished', 'Past 30 days');
  await pick(page, 'Size', '10–100 GB');
  await pick(page, 'Sort', 'Smallest first');
  await expect(rows(page)).toHaveCount(6);
  const after = await box();
  for (const [i, one] of before.entries()) expect(after[i]?.x).toBe(one?.x);
});

/* ------------------------------------------------------------ the pure functions */

const DAY = 86_400_000;
const NOW = Date.parse('2026-06-01T12:00:00Z');
const job = (patch: Partial<Job>): Job => ({
  id: 'j',
  kind: 'model',
  model_id: 'acme/thing',
  revision: 'main',
  commit: 'abcdef0123456789',
  root: '/mnt/models',
  destination: '/mnt/models/acme/thing',
  state: 'done',
  wait_reason: null,
  error: null,
  total_bytes: 5e9,
  done_bytes: 5e9,
  speed_bps: 0,
  eta_seconds: null,
  file_count: 3,
  files_done: 3,
  parquet_count: 0,
  created_at: new Date(NOW - DAY).toISOString(),
  started_at: null,
  finished_at: new Date(NOW - DAY).toISOString(),
  ...patch,
});

test('query: read from and written to the address', () => {
  expect(readLibraryQuery(new URLSearchParams(''))).toEqual(NO_FILTERS);
  const query = readLibraryQuery(new URLSearchParams('q=x&kind=dataset&owner=acme&preview=1&age=30d&size=1-10&sort=name'));
  expect(query).toEqual({ q: 'x', kind: 'dataset', owner: 'acme', preview: true, age: '30d', size: '1-10', sort: 'name' });
  expect(libraryParams(query)).toEqual({ q: 'x', kind: 'dataset', owner: 'acme', preview: '1', age: '30d', size: '1-10', sort: 'name' });
  expect(Object.values(libraryParams(NO_FILTERS)).every((value) => value === null)).toBe(true);
  expect(readLibraryQuery(new URLSearchParams('kind=space&age=2d&size=huge&sort=up&preview=yes'))).toEqual(NO_FILTERS);
  expect(activeFilters({ ...NO_FILTERS, q: '  ', sort: 'largest' })).toBe(0);
  expect(activeFilters({ ...NO_FILTERS, q: 'a', kind: 'model', owner: 'x', preview: true, age: '7d', size: 'lt1' })).toBe(6);
});

test('words, owners and folders in more than one root', () => {
  const data = job({ kind: 'dataset', model_id: 'Acme/Rows', destination: '/srv/nfs/data/datasets/Acme/Rows', revision: 'v2' });
  expect(matchesText(data, 'acme')).toBe(true);
  expect(matchesText(data, 'srv/nfs')).toBe(true);
  expect(matchesText(data, 'V2')).toBe(true);
  expect(matchesText(data, 'rows nfs')).toBe(true);
  expect(matchesText(data, 'rows mnt')).toBe(false);
  expect(matchesText(data, 'abcd')).toBe(true);
  // Commits match from the start only, with 4 characters at least.
  expect(matchesText(data, 'abc')).toBe(false);
  expect(matchesText(data, '0123')).toBe(false);
  expect(matchesText(data, '   ')).toBe(true);
  expect(ownerOf('acme/thing')).toBe('acme');
  expect(ownerOf('gpt2')).toBe('');
  expect(ownerCounts([job({}), job({ model_id: 'Beta/x' }), job({ model_id: 'gpt2' }), job({ model_id: 'acme/two' })])).toEqual([
    ['acme', 2],
    ['Beta', 1],
  ]);
});

test('age and size bounds', () => {
  const at = (days: number) => job({ finished_at: new Date(NOW - days * DAY).toISOString() });
  expect(inAge(at(6.9), '7d', NOW)).toBe(true);
  expect(inAge(at(7.1), '7d', NOW)).toBe(false);
  expect(inAge(at(29), '30d', NOW)).toBe(true);
  expect(inAge(at(31), '30d', NOW)).toBe(false);
  expect(inAge(at(364), '1y', NOW)).toBe(true);
  expect(inAge(at(400), '1y', NOW)).toBe(false);
  expect(inAge(at(4000), '', NOW)).toBe(true);
  expect(inAge(job({ finished_at: null }), '1y', NOW)).toBe(false);
  expect(inSize(999_999_999, 'lt1')).toBe(true);
  expect(inSize(1e9, 'lt1')).toBe(false);
  expect(inSize(1e9, '1-10')).toBe(true);
  expect(inSize(10e9, '10-100')).toBe(true);
  expect(inSize(100e9, 'gt100')).toBe(true);
  expect(inSize(99.9e9, 'gt100')).toBe(false);
});

test('sort and filter together', () => {
  const a = job({ id: 'a', model_id: 'zeta/a', total_bytes: 3, finished_at: new Date(NOW - 3 * DAY).toISOString() });
  const b = job({ id: 'b', model_id: 'Alpha/b', total_bytes: 1, finished_at: new Date(NOW - DAY).toISOString(), parquet_count: 2, kind: 'dataset' });
  const c = job({ id: 'c', model_id: 'mid/c', total_bytes: 3, finished_at: new Date(NOW - 2 * DAY).toISOString() });
  const ids = (jobs: Job[]) => jobs.map((one) => one.id);
  expect(ids(sortJobs([a, b, c], 'newest'))).toEqual(['b', 'c', 'a']);
  expect(ids(sortJobs([a, b, c], 'oldest'))).toEqual(['a', 'c', 'b']);
  expect(ids(sortJobs([a, b, c], 'name'))).toEqual(['b', 'c', 'a']);
  // Same size: the newest first.
  expect(ids(sortJobs([a, b, c], 'largest'))).toEqual(['c', 'a', 'b']);
  expect(ids(sortJobs([a, b, c], 'smallest'))).toEqual(['b', 'c', 'a']);
  expect(ids(filterJobs([a, b, c], { ...NO_FILTERS, preview: true }, NOW))).toEqual(['b']);
  expect(ids(filterJobs([a, b, c], { ...NO_FILTERS, kind: 'model', sort: 'oldest' }, NOW))).toEqual(['a', 'c']);
  expect(ids(filterJobs([a, b, c], { ...NO_FILTERS, owner: 'mid' }, NOW))).toEqual(['c']);
});
