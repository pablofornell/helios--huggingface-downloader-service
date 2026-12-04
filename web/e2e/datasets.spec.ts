import { expect, test, type Page } from '@playwright/test';
import { dataPresets } from '../src/lib/datasets';
import { buildTree, countSelected } from '../src/lib/files';
import { mock, open } from './helpers';

const TICKS = '#/dataset/marketlab/ticks-by-day';
const SAME = 'northwind/Aurora-30B-Instruct';
const box = /Search (models|datasets), or paste/;
const tab = (page: Page, name: string) => page.getByRole('navigation', { name: 'What to find' }).getByRole('link', { name });
const cards = (page: Page) => page.getByTestId('models').getByRole('article');
const requests = (page: Page, path: string, method = 'GET') =>
  mock(page, (world) => world.requests).then((all) => all.filter((item) => item.path === path && item.method === method));
const main = (page: Page) => page.locator('main');

test.describe('the switch on Discover', () => {
  test('is in the address, and survives a reload, Back and Forward', async ({ page }) => {
    await open(page);
    await expect(tab(page, 'Models')).toHaveAttribute('aria-current', 'page');
    await page.getByRole('radio', { name: 'Likes' }).check();
    await page.getByRole('button', { name: 'GGUF', exact: true }).click();
    await page.getByLabel(box).fill('survey');
    await expect(page).toHaveURL(/q=survey/);
    await tab(page, 'Datasets').click();
    // The words and the order stay. The filters of models mean nothing for datasets.
    await expect(page).toHaveURL(/#\/\?kind=dataset&q=survey&sort=likes$/);
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('Find a dataset for your server');
    await expect(cards(page)).toHaveCount(20);
    await page.reload();
    await expect(tab(page, 'Datasets')).toHaveAttribute('aria-current', 'page');
    await expect(page.getByLabel(box)).toHaveValue('survey');
    await expect(cards(page).first()).toContainText('survey');
    await page.goBack();
    await expect(tab(page, 'Models')).toHaveAttribute('aria-current', 'page');
    await expect(page).toHaveURL(/library=gguf/);
    await page.goForward();
    await expect(tab(page, 'Datasets')).toHaveAttribute('aria-current', 'page');
    await expect(cards(page).first()).toContainText('survey');
  });

  test('shows no stale list, also when answers come late', async ({ page }) => {
    await open(page);
    await expect(cards(page).first()).toBeVisible();
    await mock(page, (world) => world.hold('GET /models'));
    await tab(page, 'Datasets').click();
    await expect(page.getByTestId('skeletons')).toBeVisible();
    await expect(cards(page)).toHaveCount(0);
    await expect.poll(() => mock(page, (world) => world.held('GET /models'))).toBe(1);
    await tab(page, 'Models').click();
    await expect.poll(() => mock(page, (world) => world.held('GET /models'))).toBe(2);
    await mock(page, (world) => world.release('GET /models'));
    await expect(cards(page)).toHaveCount(20);
    await expect(cards(page).getByRole('link').first()).toHaveAttribute('href', /^#\/model\//);
  });

  test('keyboard: the tabs are links, and / goes to the search', async ({ page }) => {
    await open(page);
    await tab(page, 'Datasets').focus();
    await page.keyboard.press('Enter');
    await expect(tab(page, 'Datasets')).toHaveAttribute('aria-current', 'page');
    await expect(tab(page, 'Datasets')).toBeFocused();
    await page.keyboard.press('/');
    await expect(page.getByRole('textbox', { name: /Search datasets/ })).toBeFocused();
  });
});

test('datasets: cards, filters, sort, empty and error states', async ({ page }) => {
  await open(page, '#/?kind=dataset', 'datasets');
  const first = cards(page).first();
  await expect(first).toContainText(/Time Series.*Parquet.*10M–100M rows.*Downloading 40%/s);
  await expect(cards(page).filter({ hasText: 'quiz-mini' })).toContainText('In library');
  await expect(cards(page).filter({ hasText: 'solstice-prompts' })).toContainText('Gated');
  await expect(cards(page)).toHaveCount(20);
  await page.getByRole('button', { name: 'Load more' }).click();
  await expect(cards(page)).toHaveCount(34);
  await expect(page.getByRole('button', { name: 'GGUF' })).toHaveCount(0);
  // The tab of the other kind is the only place with that word.
  expect((await main(page).innerText()).match(/\bmodels?\b/gi)).toEqual(['Models']);
  await page.getByRole('button', { name: 'CSV', exact: true }).click();
  await page.getByRole('button', { name: 'Translation', exact: true }).click();
  await expect(page).toHaveURL(/kind=dataset&task=translation&library=csv/);
  await expect(cards(page)).toHaveCount(1);
  await page.getByRole('button', { name: 'Clear filters' }).click();
  await page.getByRole('radio', { name: 'Downloads' }).check();
  await expect(cards(page).first()).toContainText('quiz-mini');

  await open(page, '#/?kind=dataset&q=zzz', 'search-empty');
  await expect(page.getByRole('heading', { name: 'No datasets match' })).toBeVisible();
  await open(page, '#/?kind=dataset', 'more-fails');
  await page.getByRole('button', { name: 'Load more' }).click();
  await expect(page.getByText('The next datasets did not load.')).toBeVisible();
  await open(page, '#/?kind=dataset', 'hf-down');
  await expect(page.getByRole('heading', { name: 'Hugging Face is not reachable' })).toBeVisible();
});

test.describe('the page of a dataset', () => {
  test('facts, choices and download', async ({ page }) => {
    await open(page, '#/?kind=dataset', 'empty');
    await page.getByRole('link', { name: 'northwind/instruct-mix-2' }).click();
    await expect(page).toHaveURL(/#\/dataset\/northwind\/instruct-mix-2$/);
    await expect(page).toHaveTitle('northwind/instruct-mix-2 (dataset) · HGDS');
    await expect(page.getByTestId('kind-tag')).toBeVisible();
    await expect(page.getByRole('link', { name: 'Back to datasets' })).toHaveAttribute('href', '#/?kind=dataset');
    await expect(page.getByRole('link', { name: /Open on Hugging Face/ })).toHaveAttribute('href', 'https://huggingface.co/datasets/northwind/instruct-mix-2');
    const details = page.getByRole('complementary', { name: 'Details' });
    await expect(details).toContainText('1M–10M');
    await expect(page.getByRole('radio', { name: /All files/ })).toBeChecked();
    await expect(page.getByTestId('quants')).toHaveCount(0);
    await expect(page.getByText('Safetensors')).toHaveCount(0);
    await page.getByRole('radio', { name: /^Validation/ }).check();
    await expect(page.getByLabel('Select data/validation-00000-of-00001.parquet')).toBeChecked();
    await expect(page.getByLabel('Select README.md')).toBeChecked();
    await expect(page.getByLabel('Select raw/export.csv')).not.toBeChecked();
    await page.getByRole('radio', { name: /^CSV/ }).check();
    await expect(page.getByLabel('Select raw/export.csv')).toBeChecked();
    await expect(page.getByTestId('download-bar')).toContainText('/mnt/models/datasets/northwind/instruct-mix-2');
    expect(await main(page).innerText()).not.toMatch(/(?<!\/)\bmodels?\b/i);
    await page.getByRole('button', { name: 'Download', exact: true }).click();
    await expect(page.getByTestId('announcer')).toContainText('northwind/instruct-mix-2 (dataset) was added to Downloads.');
    const [sent] = await requests(page, '/jobs', 'POST');
    expect(sent?.body).toMatchObject({ kind: 'dataset', model_id: 'northwind/instruct-mix-2', files: ['README.md', 'LICENSE', 'raw/export.csv'] });
    await expect(page.getByText('This dataset is already in Downloads')).toBeVisible();
  });

  test('a name without an owner, a revision and its link', async ({ page }) => {
    await open(page, '#/dataset/quiz-mini', 'empty');
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('quiz-mini');
    await expect(page.getByTestId('download-bar')).toContainText('/mnt/models/datasets/quiz-mini');
    await page.getByLabel('Revision').fill('refs/convert/parquet');
    await page.keyboard.press('Enter');
    await expect(page).toHaveURL(/#\/dataset\/quiz-mini\?revision=refs%2Fconvert%2Fparquet$/);
    await expect(page.getByRole('link', { name: /Open on Hugging Face/ })).toHaveAttribute('href', 'https://huggingface.co/datasets/quiz-mini/tree/refs%2Fconvert%2Fparquet');
  });

  test('not found offers the other kind', async ({ page }) => {
    await open(page, '#/dataset/fjord/rerank-fjord-m');
    await expect(page.getByRole('heading', { name: 'Dataset or revision not found' })).toBeVisible();
    await page.getByRole('link', { name: 'Look for a model with this name' }).click();
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('fjord/rerank-fjord-m');
    await expect(page.getByTestId('file-table')).toBeVisible();
    await expect(page.getByTestId('kind-tag')).toHaveCount(0);
  });

  test('a gated dataset: the panel, the form and its address', async ({ page }) => {
    await open(page, '#/dataset/meridian-ai/solstice-prompts', 'access-ready');
    const panel = page.getByTestId('access');
    await expect(panel).toContainText('You need access to download this dataset');
    await expect(panel.getByRole('link', { name: /Hugging Face/ })).toHaveAttribute('href', 'https://huggingface.co/datasets/meridian-ai/solstice-prompts');
    await page.getByRole('button', { name: 'Request access' }).click();
    const dialog = page.getByRole('dialog', { name: 'Request access' });
    await expect(dialog.getByTestId('kind-tag')).toBeVisible();
    await dialog.getByRole('button', { name: 'Submit' }).click();
    await expect(panel).toHaveAttribute('data-status', 'pending');
    expect((await requests(page, '/access', 'POST'))[0]?.body).toMatchObject({ kind: 'dataset', id: 'meridian-ai/solstice-prompts', form_id: 'form-access-ready-1' });
  });
});

test.describe('a model and a dataset with the same id', () => {
  test('have their own page and state', async ({ page }) => {
    await open(page, `#/model/${SAME}`, 'same-id');
    await expect(page.getByText('This model is already in Downloads')).toBeVisible();
    const files = await page.getByTestId('file-table').innerText();
    await page.evaluate((hash) => (location.hash = hash), `#/dataset/${SAME}`);
    await expect(page.getByText('This dataset is in your library')).toBeVisible();
    await expect(page.getByText('You have files from this commit.')).toBeVisible();
    await expect(page.getByText(/already in Downloads/)).toHaveCount(0);
    expect(await page.getByTestId('file-table').innerText()).not.toBe(files);
    await page.goBack();
    await expect(page.getByText('This model is already in Downloads')).toBeVisible();
    await page.evaluate(() => (location.hash = '#/?kind=dataset'));
    await expect(cards(page).filter({ hasText: SAME })).toContainText('In library');
    await tab(page, 'Models').click();
    await expect(cards(page).filter({ hasText: SAME })).toContainText(/Downloading \d+%/);
  });

  test('the running model does not block the dataset', async ({ page }) => {
    await open(page, `#/dataset/${SAME}`);
    await expect(page.getByText(/already in Downloads/)).toHaveCount(0);
    await page.getByRole('button', { name: 'Download', exact: true }).click();
    await expect(page.getByTestId('announcer')).toContainText('(dataset) was added');
  });
});

test('downloads and library name datasets and link to their page', async ({ page }) => {
  await open(page, '#/downloads', 'datasets');
  const hero = page.getByTestId('job-hero');
  await expect(hero.getByTestId('kind-tag')).toBeVisible();
  await expect(hero.getByRole('link', { name: 'marketlab/ticks-by-day' })).toHaveAttribute('href', TICKS);
  await expect(hero.getByRole('progressbar', { name: 'Progress of marketlab/ticks-by-day (dataset)' })).toBeVisible();
  const failed = page.getByTestId('job-failed');
  await expect(failed.getByRole('link', { name: 'See access' })).toHaveAttribute('href', '#/dataset/meridian-ai/solstice-prompts');
  await failed.getByRole('button', { name: 'Remove meridian-ai/solstice-prompts (dataset)' }).click();
  await expect(page.getByRole('alertdialog')).toContainText('meridian-ai/solstice-prompts (dataset) leaves this list.');
  await page.keyboard.press('Escape');
  await page.getByRole('button', { name: 'Pause marketlab/ticks-by-day (dataset)' }).click();
  await expect(page.getByTestId('job-paused')).toHaveCount(1);

  await open(page, '#/library', 'datasets');
  await expect(page.locator('main h1 + p')).toHaveText(/^5 models, 2 datasets, /);
  const row = page.getByTestId('library').getByRole('listitem').filter({ hasText: 'quiz-mini' });
  await expect(row.getByTestId('kind-tag')).toBeVisible();
  await expect(row.getByRole('link', { name: 'quiz-mini', exact: true })).toHaveAttribute('href', '#/dataset/quiz-mini');
  await expect(page.getByTestId('library').getByTestId('kind-tag')).toHaveCount(2);
  await page.getByLabel('Filter by name').fill('dataset');
  await expect(page.getByTestId('library').getByRole('listitem')).toHaveCount(2);
});

test('jobs of an older server, without a kind, are models', async ({ page }) => {
  await open(page, '#/downloads', 'old-jobs', false);
  await expect(page.getByTestId('kind-tag')).toHaveCount(0);
  await expect(page.getByTestId('job-hero').getByRole('link', { name: SAME })).toHaveAttribute('href', `#/model/${SAME}`);
  const speed = page.getByTestId('total-speed');
  const before = await speed.textContent();
  await expect(speed).not.toHaveText(before!);
  await expect(page.getByTestId('job-hero').getByRole('link', { name: SAME })).toHaveAttribute('href', `#/model/${SAME}`);
  await page.evaluate((hash) => (location.hash = hash), `#/model/${SAME}`);
  await expect(page.getByText('This model is already in Downloads')).toBeVisible();
  await page.evaluate(() => (location.hash = '#/library'));
  await expect(page.locator('main h1 + p')).toHaveText(/^5 models, /);
});

test.describe('opening a link', () => {
  test.use({ permissions: ['clipboard-read', 'clipboard-write'] });

  async function paste(page: Page, text: string) {
    await page.evaluate((value) => navigator.clipboard.writeText(value), text);
    await page.keyboard.press('Control+v');
  }

  for (const [text, address] of [
    ['https://huggingface.co/datasets/marketlab/ticks-by-day', TICKS],
    ['www.huggingface.co/datasets/quiz-mini?x=1#top', '#/dataset/quiz-mini'],
    ['hf.co/datasets/quiz-mini/viewer/default/train', '#/dataset/quiz-mini'],
    ['https://huggingface.co/datasets/marketlab/ticks-by-day/blob/v2/year=2007/x.parquet', `${TICKS}?revision=v2`],
    ['https://huggingface.co/datasets/quiz-mini/resolve/refs%2Fpr%2F1/train.jsonl?download=true', '#/dataset/quiz-mini?revision=refs%2Fpr%2F1'],
    ['datasets/marketlab/ticks-by-day', TICKS],
    ['https://huggingface.co/fjord/rerank-fjord-m/discussions/2\n', '#/model/fjord/rerank-fjord-m'],
  ] as const) {
    test(`paste in the search and in the palette: ${text.trim()}`, async ({ page }) => {
      await open(page);
      await page.getByLabel(box).focus();
      await paste(page, text);
      await expect.poll(() => new URL(page.url()).hash).toBe(address);
      await expect(page.getByRole('heading', { level: 1 })).toBeFocused();
      await open(page, '#/library');
      await page.getByRole('heading', { level: 1 }).waitFor();
      await page.keyboard.press('Control+k');
      await expect(page.getByRole('combobox')).toBeFocused();
      await paste(page, text);
      await expect.poll(() => new URL(page.url()).hash).toBe(address);
      await expect(page.getByRole('dialog')).toHaveCount(0);
      await expect(page.getByRole('heading', { level: 1 })).toBeFocused();
    });
  }

  test('a paste into other text does not leave the page', async ({ page }) => {
    const link = 'https://huggingface.co/datasets/quiz-mini';
    await open(page);
    const search = page.getByLabel(box);
    for (const before of ['llama ', 'llama', 'huggingface.co/a/b', 'https://huggingface.co/a/b']) {
      await search.fill(before);
      await search.press('End');
      await paste(page, link);
      await expect(search).toHaveValue(before + link);
      expect(new URL(page.url()).hash, before).not.toContain('quiz-mini?');
      await expect(page.getByRole('heading', { level: 1 })).toHaveText('Find a model for your server');
    }
    await page.keyboard.press('Control+k');
    const palette = page.getByRole('combobox');
    await palette.fill('find ');
    await paste(page, link);
    await expect(palette).toHaveValue(`find ${link}`);
    await expect(page.getByRole('dialog')).toBeVisible();
    // Words are only pasted.
    await palette.fill('');
    await paste(page, 'northwind/Aurora-30B-Instruct');
    await expect(palette).toHaveValue('northwind/Aurora-30B-Instruct');
    await page.keyboard.press('Escape');
    // A paste over all of the text, or the rest of a typed link, is a link.
    await search.fill('llama');
    await search.selectText();
    await paste(page, link);
    await expect(page).toHaveURL(/#\/dataset\/quiz-mini$/);
    await page.goBack();
    await search.fill('https://huggingface.co/');
    await search.press('End');
    await paste(page, 'datasets/quiz-mini');
    await expect(page).toHaveURL(/#\/dataset\/quiz-mini$/);
  });

  test('a pasted link that is not supported stays, with the reason', async ({ page }) => {
    await open(page);
    await page.getByLabel(box).focus();
    await paste(page, 'https://huggingface.co/spaces/a/b');
    await expect(page.getByText('That is a Space, which is not supported.')).toBeVisible();
    await expect(page.getByRole('button', { name: 'Search', exact: true })).toBeDisabled();
    await page.keyboard.press('Enter');
    await expect(page.getByRole('heading', { level: 1 })).toHaveText('Find a model for your server');
    await page.keyboard.press('Control+k');
    await paste(page, 'https://huggingface.co/papers/1');
    await expect(page.getByRole('dialog')).toContainText('That link is not supported.');
    await page.keyboard.press('Enter');
    await expect(page.getByRole('dialog')).toBeVisible();
  });

  test('a typed link opens with Enter or the button, a dropped one too', async ({ page }) => {
    await open(page);
    const search = page.getByLabel(box);
    await search.fill('https://huggingface.co/datasets/quiz-mini/tree/v1');
    await expect(page.getByRole('link', { name: 'Open dataset quiz-mini' })).toHaveAttribute('href', '#/dataset/quiz-mini?revision=v1');
    expect(new URL(page.url()).hash).toBe('#/');
    await page.getByRole('button', { name: 'Open', exact: true }).click();
    await expect(page).toHaveURL(/#\/dataset\/quiz-mini\?revision=v1$/);
    await page.goBack();
    await search.fill('old words');
    await search.evaluate((element) => {
      const data = new DataTransfer();
      data.setData('text/uri-list', 'https://huggingface.co/datasets/marketlab/ticks-by-day');
      element.dispatchEvent(new DragEvent('drop', { dataTransfer: data, bubbles: true, cancelable: true }));
    });
    await expect(search).toHaveValue('https://huggingface.co/datasets/marketlab/ticks-by-day');
    await page.keyboard.press('Enter');
    await expect(page).toHaveURL(/#\/dataset\/marketlab\/ticks-by-day$/);
    await page.keyboard.press('Control+k');
    await page.keyboard.type('hf.co/datasets/quiz-mini');
    await expect(page.getByRole('option')).toHaveCount(1);
    await page.keyboard.press('Enter');
    await expect(page).toHaveURL(/#\/dataset\/quiz-mini$/);
  });

  test('owner/name alone: the switch decides, and the palette offers both', async ({ page }) => {
    await open(page, '#/?kind=dataset', 'datasets');
    await page.getByLabel(box).fill('marketlab/ticks-by-day');
    await expect(page.getByRole('link', { name: 'Open dataset marketlab/ticks-by-day' })).toBeVisible();
    await page.keyboard.press('Enter');
    await expect(page).toHaveURL(/#\/dataset\/marketlab\/ticks-by-day$/);
    await page.keyboard.press('Control+k');
    await page.keyboard.type('someone/new-thing');
    await expect(page.getByRole('option').nth(0)).toHaveText('Open model someone/new-thing');
    await expect(page.getByRole('option').nth(1)).toHaveText('Open dataset someone/new-thing');
    await page.getByRole('combobox').fill('northwind/instruct-mix-2');
    // The dataset that is in the library comes first.
    await expect(page.getByRole('option').nth(0)).toHaveText('Open dataset northwind/instruct-mix-2');
    await page.getByRole('combobox').fill('survey');
    await page.getByRole('option', { name: 'Search datasets for “survey”' }).click();
    await expect(page).toHaveURL(/#\/\?kind=dataset&q=survey$/);
    await page.keyboard.press('Control+k');
    await page.keyboard.type('discover: datasets');
    await page.keyboard.press('Enter');
    await expect(page).toHaveURL(/#\/\?kind=dataset$/);
  });
});

test.describe('5043 files', () => {
  /** Reads the CPU time that the page used, in ms. A busy machine does not change it. */
  async function cpuOf(page: Page): Promise<() => Promise<number>> {
    const cdp = await page.context().newCDPSession(page);
    await cdp.send('Performance.setTimeDomain', { timeDomain: 'threadTicks' });
    await cdp.send('Performance.enable');
    return async () => (await cdp.send('Performance.getMetrics')).metrics.find((one) => one.name === 'TaskDuration')!.value * 1000;
  }

  test('the tree is closed, paged and quick', async ({ page }) => {
    await open(page, '#/', 'empty');
    await expect(cards(page).first()).toBeVisible();
    const start = Date.now();
    await page.evaluate((hash) => (location.hash = hash), TICKS);
    const table = page.getByTestId('file-table');
    await expect(table.getByRole('button', { name: 'Open folder year=2007' })).toBeVisible();
    const opened = Date.now() - start;
    // The header, 20 years and 3 files.
    await expect(table.getByRole('row')).toHaveCount(24);
    await expect(page.getByText('5,043 of 5,043 files').first()).toBeVisible();

    const cpu = await cpuOf(page);
    /** One click, until the next picture. */
    const cost = async (selector: string) => {
      const before = await cpu();
      await page.evaluate(async (query) => {
        document.querySelector<HTMLElement>(query)!.click();
        await new Promise((next) => requestAnimationFrame(() => setTimeout(next)));
      }, selector);
      return (await cpu()) - before;
    };
    const costs = {
      openFolder: await cost('[aria-label="Open folder year=2007"]'),
      noFolder: await cost('[aria-label="Select folder year=2007, 252 files"]'),
      rest: await cost('[aria-label="Select all files"]'),
      none: await cost('[aria-label="Select all files"]'),
      all: await cost('[aria-label="Select all files"]'),
      one: await cost('[aria-label="Select year=2007/date=2007-01-02/part-0.parquet"]'),
      sort: await cost('[aria-label="Sort by Size"]'),
    };
    await expect(page.getByText('5,042 of 5,043 files').first()).toBeVisible();
    await expect(page.getByLabel('Select folder year=2007, 252 files')).toHaveJSProperty('indeterminate', true);
    console.log('5043 files, ms:', JSON.stringify({ opened, ...Object.fromEntries(Object.entries(costs).map(([key, value]) => [key, Math.round(value)])) }));
    expect(opened).toBeLessThan(6000);
    for (const [what, ms] of Object.entries(costs)) expect(ms, what).toBeLessThan(800);

    const typing = Date.now();
    await page.getByLabel('Filter files').fill('part-0');
    await expect(page.getByRole('button', { name: 'Show 600 more rows' })).toBeVisible();
    expect(Date.now() - typing).toBeLessThan(3000);
    expect(await table.getByRole('row').count()).toBeLessThan(310);
    await page.getByLabel('Filter files').fill('2011-03-03');
    await expect(table.getByRole('checkbox', { name: 'Select year=2011/date=2011-03-03/part-0.parquet' })).toBeVisible();
    await page.getByLabel('Filter files').fill('');
    await page.getByRole('button', { name: 'Download', exact: true }).click();
    await expect(page.getByTestId('announcer')).toContainText('was added');
    const [sent] = await requests(page, '/jobs', 'POST');
    expect((sent?.body as { files: string[] }).files).toHaveLength(5042);
  });

  test('a page with a running download of them stays quick', async ({ page }) => {
    await open(page, '#/downloads', 'datasets', false);
    const hero = page.getByTestId('job-hero');
    const list = hero.getByTestId('job-files').getByRole('listitem');
    await expect(list).toHaveCount(6);
    await hero.getByRole('button', { name: 'Show 100 more files' }).click();
    await expect(list).toHaveCount(106);
    await expect(hero.getByRole('button', { name: 'Show 100 more files' })).toBeFocused();
    await expect(hero).toContainText('106 of 5,043 files shown');
    // The CPU time of the page in six seconds with two events each, so a busy machine does not count.
    const cpu = await cpuOf(page);
    const before = await cpu();
    await page.waitForTimeout(6000);
    const used = (await cpu()) - before;
    console.log('5043 files, ms of CPU in 6 s:', Math.round(used));
    // The real code uses about 250. Sorting all files by name for every event uses about 2900.
    expect(used).toBeLessThan(2200);
    await hero.getByRole('button', { name: 'Show fewer files' }).click();
    await expect(list).toHaveCount(6);
  });

  test('the tree, the choices and the counts are cheap', () => {
    const files = Array.from({ length: 5000 }, (_, i) => ({ path: `year=${2000 + (i % 20)}/date=${i}/part-0.parquet`, size: 10, lfs: true }));
    const start = performance.now();
    const tree = buildTree(files, 'name', false, true);
    const presets = dataPresets(files);
    for (let i = 0; i < 20; i += 1) countSelected(files, presets[0]!.paths);
    const ms = performance.now() - start;
    expect(tree.children).toHaveLength(20);
    expect(ms).toBeLessThan(1500);
  });
});
