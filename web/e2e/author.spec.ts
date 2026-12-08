import { expect, test, type Page } from '@playwright/test';
import { AURORA, mock, open, overflow } from './helpers';

const cards = (page: Page) => page.getByTestId('models').getByRole('article');
const tabs = (page: Page) => page.getByRole('navigation', { name: /^Models and datasets of / });
const header = (page: Page) => page.getByTestId('author-header');
/** The `/models` requests, as their parameters. */
const lists = (page: Page) =>
  mock(page, (world) => world.requests).then((all) =>
    all.filter((item) => item.path === '/models').map((item) => Object.fromEntries(new URLSearchParams(item.query ?? ''))),
  );

test('a card leads to the page of its publisher', async ({ page }) => {
  await open(page);
  const card = page.getByTestId('models').getByRole('listitem').filter({ hasText: 'Aurora-30B-Instruct' });
  // The card stays one link; the publisher is a link of its own, outside it.
  await expect(card.getByRole('article').getByRole('link')).toHaveCount(1);
  await expect(card.getByRole('article').getByRole('link')).toHaveAccessibleName('northwind/Aurora-30B-Instruct');
  await card.getByRole('link', { name: 'Publisher northwind' }).click();

  await expect(page).toHaveURL(/#\/author\/northwind$/);
  await expect(page).toHaveTitle(/(^|· )northwind · HGDS$/);
  const title = page.getByRole('heading', { level: 1 });
  await expect(title).toHaveText('Northwind Research');
  await expect(title).toBeFocused();
  await expect(header(page)).toContainText('@northwind');
  await expect(header(page)).toContainText('Organization');
  await expect(header(page)).toContainText('Verified');
  await expect(header(page)).toContainText('124.1K followers');
  await expect(page.getByRole('link', { name: /Open on Hugging Face/ })).toHaveAttribute('href', 'https://huggingface.co/northwind');
  await expect(page.getByRole('link', { name: /Open on Hugging Face/ })).toHaveAttribute('target', '_blank');
  await expect(tabs(page).getByRole('link', { name: 'Models, 1' })).toHaveAttribute('aria-current', 'page');
  await expect(tabs(page).getByRole('link', { name: 'Datasets, 2' })).not.toHaveAttribute('aria-current');
  await expect(cards(page)).toHaveCount(1);
  // The publisher does not stand on every card of its own page.
  await expect(page.getByRole('link', { name: /^Publisher / })).toHaveCount(0);
  await expect(cards(page).getByRole('link')).toHaveAttribute('href', AURORA);

  // Discover asks for no publisher; the page asks for its own.
  const sent = await lists(page);
  expect(sent[0]!.author).toBeUndefined();
  expect(sent.at(-1)).toMatchObject({ author: 'northwind' });

  await page.goBack();
  await expect(page.getByRole('heading', { name: 'Find a model' })).toBeVisible();
});

test('the page of a model and of a dataset leads to the publisher', async ({ page }) => {
  await open(page, AURORA);
  const title = page.getByRole('heading', { level: 1 });
  await expect(title).toHaveText('northwind/Aurora-30B-Instruct');
  await title.getByRole('link', { name: 'northwind' }).click();
  await expect(page).toHaveURL(/#\/author\/northwind$/);
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Northwind Research');

  await open(page, '#/dataset/northwind/instruct-mix-2');
  await page.getByRole('heading', { level: 1 }).getByRole('link', { name: 'northwind' }).click();
  await expect(page).toHaveURL(/#\/author\/northwind\?kind=dataset$/);
  await expect(tabs(page).getByRole('link', { name: /^Datasets/ })).toHaveAttribute('aria-current', 'page');
  await expect(cards(page)).toHaveCount(2);

  // A repository without an owner has no publisher link.
  await open(page, '#/dataset/quiz-mini');
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('quiz-mini');
  await expect(page.getByRole('heading', { level: 1 }).getByRole('link')).toHaveCount(0);
});

test('tabs switch between the models and the datasets of the publisher', async ({ page }) => {
  await open(page, '#/author/community-1');
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Ines Okafor');
  await expect(header(page)).toContainText('User');
  await expect(cards(page)).toHaveCount(6);
  await tabs(page).getByRole('link', { name: 'Datasets, 4' }).click();
  await expect(page).toHaveURL(/#\/author\/community-1\?kind=dataset$/);
  await expect(tabs(page).getByRole('link', { name: 'Datasets, 4' })).toHaveAttribute('aria-current', 'page');
  await expect(page.getByRole('heading', { name: 'Datasets', level: 2 })).toBeVisible();
  await expect(cards(page)).toHaveCount(4);
  for (const link of await cards(page).getByRole('link').all()) await expect(link).toHaveAttribute('href', /^#\/dataset\/community-1\//);
  await expect(page.getByRole('link', { name: 'Back to datasets' })).toHaveAttribute('href', '#/?kind=dataset');
  await expect(page.getByRole('button', { name: 'Parquet', exact: true })).toBeVisible();
  await page.goBack();
  await expect(tabs(page).getByRole('link', { name: 'Models, 6' })).toHaveAttribute('aria-current', 'page');
  await expect(cards(page)).toHaveCount(6);
});

test('search, filter and sort stay inside the publisher', async ({ page }) => {
  await open(page, '#/author/community-1');
  await expect(cards(page)).toHaveCount(6);
  const box = page.getByRole('textbox', { name: 'Search the models of community-1' });
  await page.keyboard.press('/');
  await expect(box).toBeFocused();
  await box.fill('finetune-1');
  await expect(page.getByRole('heading', { name: 'Results for “finetune-1”' })).toBeVisible();
  await expect(cards(page)).toHaveCount(2);
  await page.getByRole('button', { name: 'GGUF', exact: true }).click();
  await expect(cards(page)).toHaveCount(1);
  await expect(cards(page)).toContainText('finetune-10-8b');
  await page.getByRole('radio', { name: 'Likes' }).check();
  await expect(page).toHaveURL(/#\/author\/community-1\?q=finetune-1&sort=likes&library=gguf$/);
  await expect.poll(async () => (await lists(page)).at(-1)).toMatchObject({ author: 'community-1', q: 'finetune-1', sort: 'likes', library: 'gguf' });

  await page.reload();
  await expect(page.getByRole('textbox', { name: 'Search the models of community-1' })).toHaveValue('finetune-1');
  await expect(page.getByRole('button', { name: 'GGUF', exact: true })).toHaveAttribute('aria-pressed', 'true');

  await page.getByRole('textbox', { name: /Search the models/ }).fill('zzz');
  await expect(page.getByRole('heading', { name: 'Ines Okafor has no models that match' })).toBeVisible();
  await page.getByRole('button', { name: 'Clear the search' }).last().click();
  await expect(page.getByRole('textbox', { name: /Search the models/ })).toHaveValue('');
  await page.getByRole('button', { name: 'Clear filters' }).first().click();
  await expect(cards(page)).toHaveCount(6);
  await expect(page).toHaveURL(/#\/author\/community-1\?sort=likes$/);
});

test('a publisher without datasets says so', async ({ page }) => {
  await open(page, '#/author/quantfield?kind=dataset');
  await expect(header(page)).toContainText('PRO');
  await expect(page.getByRole('heading', { name: 'Quantfield has no public datasets' })).toBeVisible();
  await page.getByRole('link', { name: 'Show the models' }).click();
  await expect(cards(page)).toHaveCount(1);
});

test('an unknown publisher and a name that is not valid', async ({ page }) => {
  await open(page, '#/author/nobody-here');
  await expect(page.getByRole('heading', { name: 'Publisher not found' })).toBeVisible();
  await expect(page.getByTestId('models')).toHaveCount(0);
  await expect(tabs(page)).toHaveCount(0);
  await expect(page.getByRole('link', { name: /Open on Hugging Face/ })).toHaveCount(0);
  await page.getByRole('link', { name: 'Search for “nobody-here”' }).click();
  await expect(page).toHaveURL(/#\/\?q=nobody-here$/);

  await open(page, '#/author/no%20such');
  await expect(page.getByRole('heading', { name: 'This is not a valid publisher name' })).toBeVisible();
});

test('an older server without the route still lists the repositories', async ({ page }) => {
  await open(page, '#/author/northwind', 'old-server');
  await expect(cards(page)).toHaveCount(1);
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('northwind');
  await expect(header(page)).toContainText('@northwind');
  await expect(header(page)).not.toContainText('Organization');
  await expect(header(page)).not.toContainText('did not load');
  await expect(tabs(page).getByRole('link', { name: 'Models', exact: true })).toHaveAttribute('aria-current', 'page');
  await expect(tabs(page).getByRole('link', { name: 'Datasets', exact: true })).toBeVisible();
});

test('the header keeps its height while the details load', async ({ page }) => {
  await open(page);
  await expect(cards(page)).toHaveCount(20);
  await mock(page, (world) => world.hold('GET /author'));
  await page.evaluate(() => (location.hash = '#/author/meridian-ai'));
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('meridian-ai');
  await expect.poll(() => mock(page, (world) => world.held('GET /author'))).toBe(1);
  const before = await header(page).evaluate((el) => el.parentElement!.parentElement!.getBoundingClientRect().height);
  await mock(page, (world) => world.release('GET /author'));
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Meridian AI');
  await expect(header(page)).toContainText('48.3K followers');
  const after = await header(page).evaluate((el) => el.parentElement!.parentElement!.getBoundingClientRect().height);
  expect(after).toBe(before);
});

test('a details error offers a new try, and the list still works', async ({ page }) => {
  await open(page, '#/author/northwind');
  await expect(cards(page)).toHaveCount(1);
  await mock(page, (world) => world.lose('GET /author'));
  await page.evaluate(() => (location.hash = '#/author/meridian-ai'));
  await expect(header(page)).toContainText('The details did not load.');
  await expect(cards(page)).toHaveCount(1);
  await header(page).getByRole('button', { name: 'Try again' }).click();
  await expect(header(page)).toContainText('Verified');
});

test('a single word on Discover offers the page of that publisher', async ({ page }) => {
  await open(page);
  await page.getByLabel(/Search models, or paste/).fill('northwind');
  await page.getByRole('link', { name: 'Open publisher northwind' }).click();
  await expect(page).toHaveURL(/#\/author\/northwind$/);
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('Northwind Research');
});

for (const width of [360, 1440]) {
  test(`the page fits at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    for (const hash of ['#/author/northwind', '#/author/community-1?kind=dataset', '#/author/nobody-here', '#/author/halden']) {
      await open(page, hash);
      await expect(page.getByRole('heading', { level: 1 })).toBeAttached();
      await page.waitForTimeout(300);
      expect(await overflow(page), hash).toBeLessThanOrEqual(0);
    }
  });
}

test('a name in another case opens the publisher with the right case', async ({ page }) => {
  // The Hub finds a profile in any case, but its `author=` search needs the right case.
  await open(page, '#/author/NORTHWIND?kind=dataset');
  await expect(page).toHaveURL(/#\/author\/northwind\?kind=dataset$/);
  await expect(cards(page).first()).toBeVisible();
  const last = (await lists(page)).at(-1);
  expect(last?.author).toBe('northwind');
  expect(last?.kind).toBe('dataset');
});
