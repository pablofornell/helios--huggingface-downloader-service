import { expect, expectInLibrary, expectSaved, signIn, test } from './fixtures';
import type { Hub } from './hub.mjs';

const ID = 'acme/prices';
const box = /Search (models|datasets), or paste/;

/** Days in folders, like voigtstefan/sp500. */
const addPrices = (hub: Hub, id = ID, days = 3) =>
  hub.addDataset(
    id,
    {
      'README.md': '# Prices\n',
      '.gitattributes': '*.parquet filter=lfs\n',
      'manifest.csv': 'day,rows\n',
      ...Object.fromEntries(Array.from({ length: days }, (_, i) => [`year=2007/date=2007-06-${String(i + 1).padStart(2, '0')}/part-0.parquet`, 40_000 + i])),
    },
    { tags: ['task_categories:time-series-forecasting', 'format:parquet', 'size_categories:1K<n<10K', 'license:mit'] },
  );

test('the switch shows datasets of the Hub, with their filters', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  hub.add('acme/model', { 'a.bin': 10 });
  addPrices(hub);
  hub.addDataset('squad', { 'train.json': '{}' }, { tags: ['task_categories:question-answering', 'format:json'] });
  await signIn(page, server);
  const cards = page.getByTestId('models').getByRole('listitem');
  await expect(cards).toHaveCount(1);
  await page.getByRole('link', { name: 'Datasets', exact: true }).click();
  await expect(cards).toHaveCount(2);
  await expect(cards.filter({ hasText: ID })).toContainText(/Time Series.*Parquet.*1K–10K rows/s);
  await page.getByRole('button', { name: 'JSON', exact: true }).click();
  await expect(cards).toHaveCount(1);
  await page.getByRole('button', { name: 'Question Answering', exact: true }).click();
  await expect(cards).toHaveCount(1);
  await page.reload();
  await expect(cards).toContainText('squad');
  await page.getByRole('link', { name: 'Models', exact: true }).click();
  await expect(cards).toContainText('acme/model');
});

test('a pasted link opens the dataset, and the download is complete in its own folder', async ({ page, hgds, context }) => {
  const { server, hub } = hgds;
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  await hgds.ready();
  const dataset = addPrices(hub);
  await signIn(page, server);
  await page.getByLabel(box).focus();
  await page.evaluate((link) => navigator.clipboard.writeText(link), `https://huggingface.co/datasets/${ID}/tree/main/year=2007`);
  await page.keyboard.press('Control+v');
  await expect(page).toHaveURL(/#\/dataset\/acme\/prices$/);
  const details = page.getByRole('complementary', { name: 'Details' });
  await expect(details).toContainText('mit');
  await expect(details).toContainText(dataset.commit.slice(0, 7));
  await expect(page.getByTestId('download-bar')).toContainText(`${server.models}/datasets/${ID}`);
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  await expect(page.getByText('This dataset is in your library')).toBeVisible({ timeout: 30_000 });
  await expectSaved(server, dataset);
  expect(hub.log.some((item) => item.path.startsWith(`/datasets/${ID}/resolve/${dataset.commit}/`))).toBe(true);
  await expectInLibrary(page, ID);
  const row = page.getByTestId('library').getByRole('listitem');
  await expect(row.getByTestId('kind-tag')).toBeVisible();
  await row.getByRole('link', { name: ID, exact: true }).click();
  await expect(page).toHaveURL(/#\/dataset\/acme\/prices$/);
});

test('typed links, revisions and names without an owner', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  const dataset = addPrices(hub);
  dataset.revisions['refs/pr/1'] = 'b'.repeat(40);
  addPrices(hub, 'squad');
  await signIn(page, server);
  const details = page.getByRole('complementary', { name: 'Details' });
  for (const [text, address, commit] of [
    [`www.huggingface.co/datasets/${ID}/blob/refs%2Fpr%2F1/README.md`, `#/dataset/${ID}?revision=refs%2Fpr%2F1`, 'bbbbbbb'],
    [`hf.co/datasets/${ID}/resolve/refs/pr/1/README.md?download=true`, `#/dataset/${ID}?revision=refs%2Fpr%2F1`, 'bbbbbbb'],
    ['https://huggingface.co/datasets/squad/viewer', '#/dataset/squad', hub.datasets.get('squad')!.commit.slice(0, 7)],
    [`datasets/${ID}`, `#/dataset/${ID}`, dataset.commit.slice(0, 7)],
  ] as const) {
    await page.goto(`${server.url}/#/`);
    await page.getByLabel(box).fill(text);
    await page.keyboard.press('Enter');
    await expect.poll(() => new URL(page.url()).hash).toBe(address);
    await expect(details).toContainText(commit);
  }
  await page.goto(`${server.url}/#/dataset/acme/not-there`);
  await expect(page.getByRole('heading', { name: 'Hugging Face refused access' })).toBeVisible();
  await page.goto(`${server.url}/#/dataset/${ID}?revision=nope`);
  await expect(page.getByRole('heading', { name: 'Dataset or revision not found' })).toBeVisible();
});

test('a model and a dataset with the same id do not touch each other', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  await hgds.ready();
  const model = hub.add(ID, { 'config.json': '{"a":1}', 'model.safetensors': 60_000 });
  const dataset = addPrices(hub);
  await signIn(page, server, `#/model/${ID}`);
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  await expect(page.getByText('This model is in your library')).toBeVisible({ timeout: 30_000 });
  await page.goto(`${server.url}/#/dataset/${ID}`);
  await expect(page.getByTestId('file-table')).toContainText('manifest.csv');
  await expect(page.getByText('in your library')).toHaveCount(0);
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  await expect(page.getByText('This dataset is in your library')).toBeVisible({ timeout: 30_000 });
  await expectSaved(server, model);
  await expectSaved(server, dataset);
  await page.goto(`${server.url}/#/library`);
  await expect(page.locator('main h1 + p')).toHaveText(/^1 model, 1 dataset, /);
});

test('many small files: the choice of one folder, and progress to the end', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  await hgds.ready();
  const files: Record<string, number | string> = { 'README.md': '# Many\n' };
  for (let i = 0; i < 1200; i += 1) files[`year=${2000 + (i % 4)}/date=${String(i).padStart(4, '0')}/part-0.parquet`] = 64 + i;
  const dataset = hub.addDataset('acme/many', files);
  await signIn(page, server, '#/dataset/acme/many');
  await expect(page.getByTestId('file-table').getByRole('row')).toHaveCount(6);
  await page.getByLabel('Select all files').uncheck();
  await page.getByLabel('Select folder year=2003, 300 files').check();
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  await expect(page.getByText('This dataset is in your library')).toBeVisible({ timeout: 60_000 });
  await expectSaved(server, dataset, dataset.files.map((file) => file.path).filter((path) => path.startsWith('year=2003/')));
});

test.describe('with a token', () => {
  test.use({ token: 'hf_test_token' });

  test('a gated dataset: the request goes to the dataset', async ({ page, hgds }) => {
    const { server, hub } = hgds;
    await hgds.ready();
    const model = hub.add('acme/gated', { 'a.bin': 10 }, { gated: 'manual', access: 'none', card: { extra_gated_fields: { Name: 'text' } } });
    const dataset = hub.addDataset('acme/gated', { 'train.csv': 900 }, { gated: 'auto', access: 'none', card: { extra_gated_fields: { Team: 'text' } } });
    await signIn(page, server, '#/dataset/acme/gated');
    const panel = page.getByTestId('access');
    await expect(panel).toHaveAttribute('data-status', 'none');
    await expect(panel.getByRole('link', { name: /Hugging Face/ })).toHaveAttribute('href', /\/datasets\/acme\/gated$/);
    await page.getByRole('button', { name: 'Request access' }).click();
    const dialog = page.getByRole('dialog', { name: 'Request access' });
    await dialog.getByRole('textbox', { name: 'Team', exact: true }).fill('Blue');
    await dialog.getByRole('button', { name: 'Accept and send request' }).click();
    await expect(panel).toHaveAttribute('data-status', 'granted');
    expect(dataset.asked).toEqual([{ Team: 'Blue' }]);
    expect(model.asked).toEqual([]);
    await page.getByRole('button', { name: 'Download', exact: true }).click();
    await expect(page.getByText('This dataset is in your library')).toBeVisible({ timeout: 30_000 });
    await expectSaved(server, dataset);
  });
});
