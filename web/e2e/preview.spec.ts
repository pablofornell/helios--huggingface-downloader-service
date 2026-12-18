import { expect, test, type Page } from '@playwright/test';
import { open, overflow } from './helpers';

const MIX = 'northwind/instruct-mix-2 (dataset)';
const TICKS = 'marketlab/ticks-by-day (dataset)';

async function preview(page: Page, label = MIX, scenario = 'preview') {
  await open(page, '#/library', scenario);
  await page.getByRole('link', { name: `Preview data of ${label}` }).click();
  await expect(page.getByRole('heading', { level: 1 })).toBeFocused();
}

const range = (page: Page) => page.getByTestId('row-range');
const focused = (page: Page) => page.locator('td:focus');

test('opens from the library with rows, facts and schema', async ({ page }) => {
  await preview(page);
  await expect(page).toHaveURL(/#\/library\/job-\d+\/data/);
  await expect(page.getByRole('navigation', { name: 'Main' }).first().getByRole('link', { name: 'Library' })).toHaveAttribute('aria-current', 'page');
  await expect(page.getByTestId('file-picker')).toContainText('data/test-00000-of-00002.parquet');
  await expect(page.getByTestId('file-picker')).toContainText('1 / 18');
  await expect(page.getByTestId('file-picker')).toHaveAccessibleName('File 1 of 18: data/test-00000-of-00002.parquet. Choose another file');
  const grid = page.getByRole('grid', { name: 'Rows of data/test-00000-of-00002.parquet' });
  await expect(range(page)).toHaveText('Rows 1–50 of 2,500');
  await expect(grid.getByRole('columnheader', { name: /response/ })).toBeVisible();
  await expect(grid.getByRole('row')).toHaveCount(51);
  await expect(grid).toHaveAttribute('aria-rowcount', '2501');
  const facts = page.getByTestId('file-facts');
  await expect(facts).toContainText('Rows2,500');
  await expect(facts).toContainText('Columns15');
  await expect(facts).toContainText('parquet-cpp-arrow version 14.0.1');
  // Every kind of value has its own form.
  await expect(grid.getByText('null').first()).toBeVisible();
  await expect(grid.getByText(/^(PNG|JPG) · /).first()).toBeVisible();
  await expect(grid.getByText('768 items').first()).toBeVisible();

  await page.getByRole('tab', { name: /Schema/ }).click();
  await expect(page).toHaveURL(/view=schema/);
  const schema = page.getByTestId('schema');
  await expect(schema.getByRole('row')).toHaveCount(17);
  await expect(schema).toContainText('decimal(10, 2)');
  await expect(schema).toContainText('timestamp[us, UTC]');
  await expect(schema).toContainText('struct<lang: string, tokens: int32, model: string>');
  await page.reload();
  await expect(page.getByRole('tab', { name: /Schema/ })).toHaveAttribute('aria-selected', 'true');
});

test('pages, go to row, page size and the address', async ({ page }) => {
  await preview(page);
  await page.getByRole('button', { name: 'Next page' }).click();
  await expect(range(page)).toHaveText('Rows 51–100 of 2,500');
  await expect(page).toHaveURL(/row=50/);
  await page.getByRole('button', { name: 'Last page' }).click();
  await expect(range(page)).toHaveText('Rows 2,451–2,500 of 2,500');
  await expect(page.getByRole('button', { name: 'Next page' })).toBeDisabled();
  await page.getByRole('button', { name: 'First page' }).click();
  await expect(range(page)).toHaveText('Rows 1–50 of 2,500');

  await page.getByLabel('Go to row').fill('1234');
  await page.keyboard.press('Enter');
  await expect(range(page)).toHaveText('Rows 1,201–1,250 of 2,500');
  await expect(page.locator('tr:has(td:focus) th')).toHaveText('1234');

  await page.getByLabel('Rows per page').selectOption('100');
  await expect(range(page)).toHaveText('Rows 1,201–1,300 of 2,500');
  await page.reload();
  await expect(range(page)).toHaveText('Rows 1,201–1,300 of 2,500');

  await page.getByLabel('Go to row').fill('99999');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('alert')).toHaveText('Type a row number from 1 to 2,500.');

  // Fast clicks: old requests stop, and the last page wins.
  await page.getByRole('button', { name: 'First page' }).click();
  await expect(range(page)).toHaveText('Rows 1–100 of 2,500');
  for (let i = 0; i < 3; i += 1) await page.getByRole('button', { name: 'Next page' }).click();
  await expect(range(page)).toHaveText('Rows 301–400 of 2,500');
});

test('a large page stops early and the next one goes on from there', async ({ page }) => {
  await preview(page);
  await page.getByLabel('Rows per page').selectOption('200');
  await expect(range(page)).toContainText('Rows 1–120 of 2,500');
  await expect(page.getByText('The rows are large, so this page has fewer rows.')).toBeAttached();
  await page.getByRole('button', { name: 'Next page' }).click();
  await expect(range(page)).toContainText('Rows 121–240 of 2,500');
});

test('go to a row behind a short page, and the focus stays where the user put it', async ({ page }) => {
  await preview(page);
  await page.getByLabel('Rows per page').selectOption('200');
  await expect(range(page)).toContainText('Rows 1–120 of 2,500');
  // Row 150 is on the page from 1, but that page stops at 120: the preview goes on to the row.
  await page.getByLabel('Go to row').fill('150');
  await page.keyboard.press('Enter');
  await expect(range(page)).toContainText('Rows 150–269 of 2,500');
  await expect(page.locator('tr:has(td:focus) th')).toHaveText('150');
  await expect(page).toHaveURL(/row=149/);
  // The row was used: later pages do not pull the focus into the grid.
  const next = page.getByRole('button', { name: 'Next page' });
  await next.focus();
  await page.keyboard.press('Enter');
  await expect(range(page)).toContainText('Rows 270–389 of 2,500');
  await expect(next).toBeFocused();
  // A go-to whose answer is lost leaves nothing behind: the retry does not pull the focus.
  const id = /library\/(job-\d+)\//.exec(page.url())![1]!;
  await page.evaluate((job) => (window as never as { __mock: { lose(request: string): void } }).__mock.lose(`GET /jobs/${job}/preview`), id);
  await page.getByLabel('Go to row').fill('1000');
  await page.keyboard.press('Enter');
  const panel = page.locator('#preview-panel');
  await expect(panel.getByRole('heading', { name: 'The HGDS server does not answer' })).toBeVisible();
  await panel.getByRole('button', { name: 'Try again' }).click();
  await expect(range(page)).toContainText('Rows 801–920 of 2,500');
  await expect(page.locator('td:focus')).toHaveCount(0);
});

test('the address accepts only whole row numbers and known page sizes', async ({ page }) => {
  await preview(page);
  await expect(range(page)).toHaveText('Rows 1–50 of 2,500');
  const base = page.url().split('?')[0]!.replace(/#.*$/, '');
  const hash = new URL(page.url()).hash.split('?')[0];
  for (const query of ['row=1e21&rows=7', 'row=-5&rows=50.0', 'row=2.5&rows=1e2', 'row=99999999999999999999']) {
    await page.goto(`${base}?scenario=preview&freeze=1${hash}?${query}`);
    await expect(range(page)).toHaveText('Rows 1–50 of 2,500');
  }
  await page.goto(`${base}?scenario=preview&freeze=1${hash}?row=100&rows=25`);
  await expect(range(page)).toHaveText('Rows 101–125 of 2,500');
});

test('a file with 2,000 columns draws only the columns in view, and names like constructor work', async ({ page }) => {
  await preview(page);
  await page.getByTestId('file-picker').click();
  await page.getByRole('combobox', { name: 'Find a file' }).fill('wide/');
  const started = Date.now();
  await page.keyboard.press('Enter');
  const grid = page.getByRole('grid', { name: 'Rows of wide/features.parquet' });
  await expect(range(page)).toHaveText('Rows 1–50 of 500');
  console.log(`2,000 columns, ms to the first page: ${Date.now() - started}`);
  expect(Date.now() - started).toBeLessThan(3000);
  await expect(grid).toHaveAttribute('aria-colcount', '2001');
  // CSS locators: role queries over many cells are slow in the test.
  await expect(grid.locator('tbody tr')).toHaveCount(50);
  const drawn = await grid.locator('thead th[role="columnheader"]').count();
  expect(drawn).toBeGreaterThan(5);
  expect(drawn).toBeLessThan(40);
  for (const name of ['constructor', '__proto__', 'toString', 'hasOwnProperty']) {
    await expect(grid.locator(`thead th[title^="${name} ·"]`)).toBeVisible();
  }
  // The width of the table is a number of pixels, also with these names.
  const width = () => grid.evaluate((el) => (el as HTMLElement).style.width);
  expect(await width()).toMatch(/^\d+px$/);
  const before = parseInt(await width(), 10);
  expect(before).toBeGreaterThan(2000 * 100);
  const handle = grid.locator('thead th[title^="constructor ·"] .resize');
  const box = (await handle.boundingBox())!;
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.down();
  await page.mouse.move(box.x + 120, box.y + box.height / 2, { steps: 4 });
  await page.mouse.up();
  expect(await width()).toMatch(/^\d+px$/);
  expect(parseInt(await width(), 10)).toBeGreaterThan(before + 80);

  // The keyboard reaches the last column: it is drawn when the focus gets there.
  await grid.locator('td').first().click();
  await expect(page.getByTestId('inspector').getByRole('heading', { name: 'constructor' })).toBeVisible();
  await expect(page.getByTestId('inspector-value')).toHaveText('sample-0');
  await page.keyboard.press('Escape');
  await page.keyboard.press('End');
  await expect(focused(page)).toHaveAttribute('aria-colindex', '2001');
  expect(await grid.locator('thead th[role="columnheader"]').count()).toBeLessThan(40);
  await page.keyboard.press('ArrowLeft');
  await expect(focused(page)).toHaveAttribute('aria-colindex', '2000');
  await page.keyboard.press('Home');
  await expect(focused(page)).toHaveAttribute('aria-colindex', '2');
  // Scrolling draws the columns that come into view.
  await grid.evaluate((el) => el.parentElement!.scrollTo({ left: 128 * 1000 }));
  await expect(grid.locator('thead th[title^="f1000 ·"]')).toBeAttached();
  await page.getByRole('button', { name: 'Next page' }).click();
  await expect(range(page)).toHaveText('Rows 51–100 of 500');
});

test('a value that the server left out is a quiet mark', async ({ page }) => {
  await preview(page);
  const cell = page.locator('tr:has(th:text-is("8")) td').nth(8);
  await expect(cell).toHaveText('…');
  await expect(cell.locator('span[title]').first()).toHaveAttribute('title', 'Not sent: the value is too deep, or the answer was full.');
  await cell.click();
  await expect(page.getByTestId('inspector-value')).toHaveText('Not sent: the value is too deep, or the answer was full.');
});

test('keyboard moves the focus and the inspector shows the value', async ({ page }) => {
  await preview(page);
  const grid = page.getByRole('grid');
  await expect(range(page)).toHaveText('Rows 1–50 of 2,500');
  // One cell is in the tab order.
  await expect(grid.locator('td[tabindex="0"]')).toHaveCount(1);
  await grid.locator('td[tabindex="0"]').focus();
  await page.keyboard.press('ArrowRight');
  await page.keyboard.press('ArrowRight');
  await page.keyboard.press('ArrowDown');
  await expect(focused(page)).toHaveAttribute('aria-colindex', '4');
  await expect(page.locator('tr:has(td:focus) th')).toHaveText('2');
  await page.keyboard.press('End');
  await expect(focused(page)).toHaveAttribute('aria-colindex', '16');
  await page.keyboard.press('Home');
  await expect(focused(page)).toHaveAttribute('aria-colindex', '2');

  await page.keyboard.press('Enter');
  const inspector = page.getByTestId('inspector');
  await expect(inspector.getByRole('heading', { name: 'id' })).toBeVisible();
  await expect(inspector).toContainText('Row 2');
  await expect(inspector.getByTestId('inspector-value')).toHaveText('1000001');
  // The panel follows the focus.
  await page.keyboard.press('ArrowRight');
  await expect(inspector.getByRole('heading', { name: 'prompt' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(inspector).toHaveCount(0);
  await expect(focused(page)).toHaveAttribute('aria-colindex', '3');

  // Page Down goes to the next page and keeps the focus in the grid.
  await page.keyboard.press('PageDown');
  await expect(range(page)).toHaveText('Rows 51–100 of 2,500');
  await expect(focused(page)).toHaveAttribute('aria-colindex', '3');

  // A click opens the inspector too, with the whole value and a copy button.
  await grid.getByRole('gridcell').nth(2).click();
  await expect(inspector.getByRole('heading', { name: 'response' })).toBeVisible();
  await expect(inspector.getByRole('button', { name: 'Copy value' })).toBeVisible();
  await inspector.getByRole('button', { name: 'Close' }).click();
  await expect(inspector).toHaveCount(0);
});

test('on a phone the inspector is a dialog', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 800 });
  await preview(page);
  await page.getByRole('grid').getByRole('gridcell').first().click();
  const dialog = page.getByRole('dialog');
  await expect(dialog.getByRole('heading', { name: 'id' })).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(dialog).toHaveCount(0);
  await expect(focused(page)).toHaveAttribute('aria-colindex', '2');
  expect(await overflow(page)).toBeLessThanOrEqual(0);
});

test('a file that is not Parquet shows the error, and another file works', async ({ page }) => {
  await preview(page);
  await page.getByTestId('file-picker').click();
  await page.getByRole('combobox', { name: 'Find a file' }).fill('legacy');
  await expect(page.getByRole('option')).toHaveCount(1);
  await page.keyboard.press('Enter');
  await expect(page.getByRole('heading', { name: 'HGDS cannot read this file' })).toBeVisible();
  await expect(page.getByText(/Parquet magic bytes not found/)).toBeVisible();
  await expect(page).toHaveURL(/file=raw%2Flegacy-export\.parquet/);
  // A file that is too large for the preview gives the same code with another reason.
  await page.getByRole('button', { name: 'Previous file' }).click();
  await expect(page.getByTestId('file-picker')).toContainText('raw/huge-export.parquet');
  await expect(page.getByRole('heading', { name: 'HGDS cannot read this file' })).toBeVisible();
  await expect(page.getByText('Server message: the file needs too much memory or time to read')).toBeVisible();
  await page.getByRole('button', { name: 'Previous file' }).click();
  await expect(page.getByTestId('file-picker')).toContainText('data/validation-00000-of-00001.parquet');
  await expect(range(page)).toHaveText('Rows 1–50 of 5,000');
});

test('thousands of files: the list is short, search finds one, an empty file says so', async ({ page }) => {
  await preview(page, TICKS);
  await expect(page.getByTestId('file-picker')).toContainText('1 / 5,040');
  await page.getByTestId('file-picker').click();
  await expect(page.getByText('150 of 5,040 files. Type to find others.')).toBeVisible();
  expect(await page.getByRole('option').count()).toBeLessThanOrEqual(150);
  const started = Date.now();
  await page.getByRole('combobox', { name: 'Find a file' }).fill('date=2008-01-02');
  await expect(page.getByRole('option')).toHaveCount(1);
  expect(Date.now() - started).toBeLessThan(1500);
  await page.keyboard.press('Enter');
  await expect(page.getByRole('heading', { name: 'This file has no rows' })).toBeVisible();
  await page.getByRole('button', { name: 'Schema', exact: true }).click();
  await expect(page.getByTestId('schema')).toContainText('timestamp[ns]');
});

test('only downloads with Parquet files offer a preview', async ({ page }) => {
  await open(page, '#/library', 'preview');
  const rows = page.getByTestId('library').getByRole('listitem');
  for (const name of ['quiz-mini (dataset)', 'fjord/rerank-fjord-m']) {
    const row = rows.filter({ hasText: name.replace(' (dataset)', '') });
    await expect(row.getByRole('button', { name: /^Delete/ })).toBeVisible();
    await expect(row.getByRole('link', { name: /^Preview data of/ })).toHaveCount(0);
  }
  await expect(page.getByRole('link', { name: `Preview data of ${MIX}` })).toBeVisible();
});

test('no Parquet files and a job that is gone', async ({ page }) => {
  // The Library has no link to it, but an old bookmark can still open it.
  await open(page, '#/library', 'preview');
  await expect(page.getByTestId('library')).toBeVisible();
  const id = await page.evaluate(async () => {
    const { jobs } = (await (await fetch('/api/jobs')).json()) as { jobs: { id: string; model_id: string }[] };
    return jobs.find((job) => job.model_id === 'quiz-mini')!.id;
  });
  await open(page, `#/library/${id}/data`, 'preview');
  await expect(page.getByRole('heading', { name: 'No Parquet files to show' })).toBeVisible();
  await page.getByRole('link', { name: 'Go to the library' }).click();
  await expect(page.getByRole('heading', { name: 'Library', level: 1 })).toBeVisible();

  await open(page, '#/library/job-999/data', 'preview');
  await expect(page.getByRole('heading', { name: 'This download is not in the list' })).toBeVisible();
  await expect(page.getByText('It may have been deleted from the library.')).toBeVisible();
});

test('storage that is offline shows its error', async ({ page }) => {
  await preview(page, MIX, 'preview-offline');
  await expect(page.locator('#preview-panel').getByRole('heading', { name: 'The download folder is not reachable' })).toBeVisible();
  await expect(page.locator('#preview-panel').getByRole('button', { name: 'Try again' })).toBeVisible();
});

for (const width of [360, 768, 1280]) {
  test(`no horizontal overflow at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    await preview(page);
    await expect(range(page)).toHaveText('Rows 1–50 of 2,500');
    expect(await overflow(page)).toBeLessThanOrEqual(0);
    await page.getByRole('tab', { name: /Schema/ }).click();
    await expect(page.getByTestId('schema')).toBeVisible();
    expect(await overflow(page)).toBeLessThanOrEqual(0);
  });
}
