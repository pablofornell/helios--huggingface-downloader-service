import { addSmall, expect, signIn, test } from './fixtures';

const box = /Search models/;

test('search, filter, sort and load more', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  for (let i = 0; i < 65; i += 1) {
    const n = String(i).padStart(2, '0');
    hub.add(`acme/model-${n}`, { 'a.bin': 10 }, { likes: i, tags: i % 10 === 0 ? ['gguf'] : [] });
  }
  hub.add('other/needle', { 'a.bin': 10 });
  await signIn(page, server);
  const cards = page.getByTestId('models').getByRole('listitem');
  await expect(cards).toHaveCount(30);
  await page.getByRole('button', { name: 'Load more' }).click();
  await expect(cards).toHaveCount(60);
  await page.getByRole('button', { name: 'Load more' }).click();
  await expect(cards).toHaveCount(66);
  await expect(page.getByRole('button', { name: 'Load more' })).toBeHidden();

  await page.getByText('Likes', { exact: true }).click();
  await expect(cards.first()).toContainText('model-64');
  await page.getByRole('button', { name: 'GGUF', exact: true }).first().click();
  await expect(cards).toHaveCount(7);
  await page.getByRole('button', { name: 'Clear filters' }).first().click();
  await page.getByLabel(box).fill('needle');
  await expect(cards).toHaveCount(1);
  await page.getByLabel(box).fill('no such thing');
  await expect(page.getByRole('heading', { name: 'No models match' })).toBeVisible();
});

test('a pasted link opens the model at its revision', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  const model = addSmall(hub);
  model.revisions['refs/pr/1'] = 'b'.repeat(40);
  await signIn(page, server);
  await page.getByLabel(box).fill(`https://huggingface.co/${model.id}/blob/main/config.json`);
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(/#\/model\/acme\/small-model$/);
  await expect(page.getByRole('complementary', { name: 'Details' })).toContainText('apache-2.0');

  await page.goto(`${server.url}/#/`);
  await page.getByLabel(box).fill(`https://huggingface.co/${model.id}/tree/refs%2Fpr%2F1`);
  await page.keyboard.press('Enter');
  await expect(page.getByRole('complementary', { name: 'Details' })).toContainText('bbbbbbb');

  await page.goto(`${server.url}/#/`);
  await page.getByLabel(box).fill('https://huggingface.co/spaces/acme/demo');
  await expect(page.getByText('That is a Space, which is not supported.')).toBeVisible();
  await page.getByLabel(box).fill('acme/not-there');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('heading', { name: 'Hugging Face refused access' })).toBeVisible();
  await page.goto(`${server.url}/#/model/${model.id}?revision=nope`);
  await expect(page.getByRole('heading', { name: 'Model or revision not found' })).toBeVisible();
  // The search text is limited. The server says why it refused.
  await page.goto(`${server.url}/#/?q=${'x'.repeat(300)}`);
  await expect(page.getByText('The search text is too long.')).toBeVisible();
});

test('Hub trouble is explained, and trying again works', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  addSmall(hub);
  hub.fail.api = 500;
  await signIn(page, server);
  await expect(page.getByRole('heading', { name: 'Hugging Face is not reachable' })).toBeVisible();
  hub.fail.api = 429;
  await page.getByRole('button', { name: 'Try again' }).click();
  await expect(page.getByRole('heading', { name: 'Hugging Face asked us to slow down' })).toBeVisible();
  await expect(page.getByText('Try again in 2 seconds.')).toBeVisible();
  hub.heal();
  await page.getByRole('button', { name: 'Try again' }).click();
  await expect(page.getByTestId('models').getByRole('listitem')).toHaveCount(1);
});

test('model page: facts, presets and the files that a download takes', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  await hgds.ready();
  const model = hub.add(
    'acme/Big-GGUF',
    {
      'README.md': '# Big\n',
      'config.json': '{}',
      'Big-Q4_K_M.gguf': 90_000,
      'Big-Q8_0-00001-of-00002.gguf': 90_000,
      'Big-Q8_0-00002-of-00002.gguf': 40_000,
      'mmproj-Big-f16.gguf': 20_000,
    },
    { tags: ['gguf', 'license:mit'], library_name: 'gguf' },
  );
  await signIn(page, server, `#/model/${model.id}`);
  const details = page.getByRole('complementary', { name: 'Details' });
  await expect(details).toContainText('mit');
  await expect(details).toContainText(model.commit.slice(0, 7));
  await expect(page.getByRole('radio', { name: /Q4_K_M/ })).toBeChecked();
  await page.getByRole('radio', { name: /Q8_0.*2 parts/ }).check();
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  await expect(page.getByText('This model is in your library')).toBeVisible({ timeout: 30_000 });
  const names = (await server.list(model.id)).sort();
  expect(names).toEqual(['Big-Q8_0-00001-of-00002.gguf', 'Big-Q8_0-00002-of-00002.gguf', 'README.md', 'config.json', 'mmproj-Big-f16.gguf']);
});

test('an old name works: the badges and the folder use the new name', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  await hgds.ready();
  addSmall(hub, 'new-org/small');
  hub.renamed.set('small', 'new-org/small');
  await signIn(page, server, '#/model/small');
  await expect(page.getByRole('heading', { level: 1 })).toHaveText('new-org/small');
  await expect(page.getByTestId('download-bar')).toContainText(`${server.models}/new-org/small`);
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  await expect(page.getByText('This model is in your library')).toBeVisible({ timeout: 30_000 });
});

test('a gated model without a token', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  await hgds.ready();
  hub.add('acme/gated', { 'model.safetensors': 2000 }, { gated: 'auto' });
  await signIn(page, server, '#/model/acme/gated');
  await expect(page.getByTestId('access')).toHaveAttribute('data-status', 'no_token');
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  await page.goto(`${server.url}/#/downloads`);
  await expect(page.getByTestId('job-failed')).toContainText('Hugging Face refused access');
});

test('the download is exactly what the page showed, also when the author pushes meanwhile', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  const call = await hgds.ready();
  const model = addSmall(hub);
  await signIn(page, server, `#/model/${model.id}`);
  await expect(page.getByTestId('file-table')).toBeVisible();
  const shown = model.commit;
  model.revisions.before = shown;
  model.commit = 'c'.repeat(40);
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  await expect(page.getByText('This model is in your library')).toBeVisible({ timeout: 30_000 });
  const { jobs } = await call('GET', '/jobs');
  expect(jobs[0]).toMatchObject({ model_id: model.id, revision: 'main', commit: shown });
  expect(hub.log.filter((item) => item.path.includes('/resolve/')).every((item) => item.path.includes(shown))).toBe(true);
});
