import { expect, test } from '@playwright/test';
import { open } from './helpers';

const box = /Search models, or paste/;

test('lists models and loads more without duplicates', async ({ page }) => {
  await open(page);
  const cards = page.getByTestId('models').getByRole('article');
  await expect(cards).toHaveCount(20);
  await page.getByRole('button', { name: 'Load more' }).click();
  await expect(cards).toHaveCount(40);
  await page.getByRole('button', { name: 'Load more' }).click();
  await expect(page.getByText('That is everything.')).toBeVisible();
  const links = await cards.getByRole('link').evaluateAll((all) => all.map((a) => a.getAttribute('href')));
  expect(new Set(links).size).toBe(links.length);
});

test('search, sort and filters are kept in the address', async ({ page }) => {
  await open(page);
  await page.getByLabel(box).fill('finetune');
  await expect(page.getByRole('heading', { name: 'Results for “finetune”' })).toBeVisible();
  await page.getByRole('radio', { name: 'Likes' }).check();
  await page.getByRole('button', { name: 'GGUF', exact: true }).click();
  await expect(page).toHaveURL(/q=finetune&sort=likes&library=gguf/);
  await expect(page.getByTestId('models').getByRole('article')).toHaveCount(17);
  await page.reload();
  await expect(page.getByLabel(box)).toHaveValue('finetune');
  await expect(page.getByRole('button', { name: 'GGUF', exact: true })).toHaveAttribute('aria-pressed', 'true');
  await page.getByRole('button', { name: 'Clear filters' }).click();
  await expect(page).not.toHaveURL(/library/);
});

test('owner/name and links open the model page', async ({ page }) => {
  await open(page);
  await page.getByLabel(box).fill('northwind/Aurora-30B-Instruct');
  await expect(page.getByRole('link', { name: 'Open model northwind/Aurora-30B-Instruct' })).toBeVisible();
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(/#\/model\/northwind\/Aurora-30B-Instruct$/);
  await page.goBack();
  await page.getByLabel(box).fill('https://huggingface.co/fjord/rerank-fjord-m/tree/v2?x=1');
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(/#\/model\/fjord\/rerank-fjord-m\?revision=v2$/);
});

test('a pasted link opens at once', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await open(page);
  await page.evaluate(() => navigator.clipboard.writeText('https://hf.co/fjord/rerank-fjord-m'));
  await page.getByLabel(box).focus();
  await page.keyboard.press('Control+v');
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('fjord/rerank-fjord-m');
});

test('links that are no model and no dataset are explained', async ({ page }) => {
  await open(page);
  await page.getByLabel(box).fill('https://huggingface.co/spaces/a/b');
  await expect(page.getByText('That is a Space, which is not supported.')).toBeVisible();
  await page.getByLabel(box).fill('https://example.com/a/b');
  await expect(page.getByText('That link is not supported.')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Search', exact: true })).toBeDisabled();
});

test('slash focuses the search box', async ({ page }) => {
  await open(page);
  await expect(page.getByTestId('models')).toBeVisible();
  await page.keyboard.press('/');
  await expect(page.getByLabel(box)).toBeFocused();
});

test('cards show what is already on the server', async ({ page }) => {
  await open(page);
  const card = (name: string) => page.getByRole('article').filter({ hasText: name });
  await expect(card('whisper-grande-v3')).toContainText('In library');
  await expect(card('Aurora-30B')).toContainText(/Downloading \d+%/);
  await expect(card('Solstice-70B')).toContainText('Gated');
});

test('loading, empty and error states', async ({ page }) => {
  await open(page, '#/', 'slow');
  await expect(page.getByTestId('skeletons')).toBeVisible();
  await open(page, '#/?q=zzz', 'search-empty');
  await expect(page.getByRole('heading', { name: 'No models match' })).toBeVisible();
  await open(page, '#/', 'hf-down');
  await expect(page.getByRole('heading', { name: 'Hugging Face is not reachable' })).toBeVisible();
  await open(page, '#/', 'hf-limited');
  await expect(page.getByText('Try again in 30 seconds.')).toBeVisible();
  await open(page, '#/', 'more-fails');
  await page.getByRole('button', { name: 'Load more' }).click();
  await expect(page.getByText('The next models did not load.')).toBeVisible();
});

test('back returns to the same list and place', async ({ page }) => {
  await open(page);
  await page.getByRole('button', { name: 'Load more' }).click();
  await expect(page.getByTestId('models').getByRole('article')).toHaveCount(40);
  await page.evaluate(() => window.scrollTo(0, 1500));
  await page.getByRole('link', { name: 'community-4/finetune-13-8b' }).click();
  await expect(page.getByRole('heading', { level: 1 })).toBeFocused();
  await page.goBack();
  await expect(page.getByTestId('models').getByRole('article')).toHaveCount(40);
  expect(await page.evaluate(() => window.scrollY)).toBeGreaterThan(1000);
});

test('a page of an owner opens no model', async ({ page }) => {
  await open(page);
  await page.getByLabel(/Search models/).last().fill('https://huggingface.co/northwind/viewer');
  await expect(page.getByText('That link is not supported.')).toBeVisible();
  await page.keyboard.press('Enter');
  await expect(page).not.toHaveURL(/#\/model\//);
});
