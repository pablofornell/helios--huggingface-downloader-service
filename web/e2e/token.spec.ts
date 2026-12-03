import { expect, test } from '@playwright/test';
import { holds, mock, open } from './helpers';

const SECRET = 'hf_secret_value';

test('without a token: save one, and it is forgotten on the page', async ({ page }) => {
  await open(page, '#/settings', 'no-token');
  const card = page.getByTestId('token');
  await expect(card).toContainText('No token is set');
  const field = card.getByLabel('Access token');
  await expect(field).toHaveAttribute('type', 'password');
  await expect(field).toHaveAttribute('autocomplete', 'off');
  const link = card.getByRole('link', { name: /huggingface\.co\/settings\/tokens/ });
  await expect(link).toHaveAttribute('href', 'https://huggingface.co/settings/tokens');
  await expect(link).toHaveAttribute('rel', /noopener/);
  const save = card.getByRole('button', { name: 'Save token' });
  await expect(save).toBeDisabled();
  await field.fill('   ');
  await expect(save).toBeDisabled();
  await field.fill(`  ${SECRET}  `);
  await card.getByRole('button', { name: 'Show token' }).click();
  await expect(field).toHaveAttribute('type', 'text');
  await card.getByRole('button', { name: 'Hide token' }).click();
  await expect(field).toHaveAttribute('type', 'password');
  await page.getByRole('button', { name: 'Show token' }).click();
  expect(await holds(page, SECRET)).toBe(true);
  await save.click();

  await expect(card.getByTestId('token-state')).toContainText('Signed in as grace-h');
  await expect(card.getByTestId('token-state')).toContainText('Saved here');
  await expect(page.getByTestId('announcer')).toContainText('You are signed in to Hugging Face as grace-h.');
  const sent = (await mock(page, (world) => world.requests)).filter((item) => item.path === '/token');
  expect(sent).toEqual([{ method: 'PUT', path: '/token', body: { token: SECRET } }]);
  expect(await holds(page, SECRET)).toBe(false);
  await card.getByRole('button', { name: 'Replace' }).click();
  await expect(card.getByLabel('New access token')).toHaveValue('');
  await expect(card.getByLabel('New access token')).toHaveAttribute('type', 'password');
  expect(await page.evaluate(() => JSON.stringify({ ...localStorage, ...sessionStorage }))).not.toContain(SECRET);
});

test('a saved token: user and source, and a replace that can be stopped', async ({ page }) => {
  await open(page, '#/settings');
  const card = page.getByTestId('token');
  await expect(card).toContainText('Signed in as ada-l');
  await expect(card).toContainText('Saved here');
  await expect(card.getByLabel('New access token')).toBeHidden();
  const replace = card.getByRole('button', { name: 'Replace' });
  await replace.click();
  const field = card.getByLabel('New access token');
  await expect(field).toBeFocused();
  await field.fill(SECRET);
  await card.getByRole('button', { name: 'Cancel' }).click();
  await expect(field).toBeHidden();
  await expect(replace).toBeFocused();
  await replace.click();
  await expect(field).toHaveValue('');
  await field.fill(SECRET);
  await page.keyboard.press('Enter');
  await expect(card).toContainText('Signed in as grace-h');
  await expect(field).toBeHidden();
});

test('a token from HF_TOKEN cannot be removed here, but another one is used first', async ({ page }) => {
  await open(page, '#/settings', 'env-token');
  const card = page.getByTestId('token');
  await expect(card).toContainText('A token is set');
  await expect(card).toContainText('From HF_TOKEN');
  await expect(card.getByRole('button', { name: 'Remove' })).toHaveCount(0);
  await card.getByRole('button', { name: 'Use another token' }).click();
  await card.getByLabel('New access token').fill(SECRET);
  await card.getByRole('button', { name: 'Save token' }).click();
  await expect(card).toContainText('Saved here');
  await expect(card.getByRole('button', { name: 'Remove' })).toBeVisible();
});

test('remove asks first', async ({ page }) => {
  await open(page, '#/settings');
  const card = page.getByTestId('token');
  const remove = card.getByRole('button', { name: 'Remove' });
  await remove.click();
  const question = page.getByRole('alertdialog', { name: 'Remove the token?' });
  await expect(question).toContainText('If HF_TOKEN is set on the server');
  await question.getByRole('button', { name: 'Cancel' }).click();
  await expect(card).toContainText('Signed in as ada-l');
  expect((await mock(page, (world) => world.requests)).some((item) => item.method === 'DELETE')).toBe(false);
  await remove.click();
  await question.getByRole('button', { name: 'Remove token' }).click();
  await expect(card).toContainText('No token is set');
  await expect(card.getByLabel('Access token')).toBeFocused();
  await expect(page.getByTestId('announcer')).toContainText('The token is removed.');
});

test('after a remove the token from HF_TOKEN counts again', async ({ page }) => {
  await open(page, '#/settings', 'both-tokens');
  const card = page.getByTestId('token');
  await card.getByRole('button', { name: 'Remove' }).click();
  await page.getByRole('button', { name: 'Remove token' }).click();
  await expect(card).toContainText('From HF_TOKEN');
});

test('a wrong token is explained and stays in the field', async ({ page }) => {
  await open(page, '#/settings', 'no-token');
  const card = page.getByTestId('token');
  const field = card.getByLabel('Access token');
  await field.fill('hf_bad_token');
  await card.getByRole('button', { name: 'Save token' }).click();
  await expect(card.getByRole('alert')).toContainText('Hugging Face does not know this token');
  await expect(field).toHaveAttribute('aria-invalid', 'true');
  await expect(field).toHaveValue('hf_bad_token');
  await expect(field).toBeFocused();
  await expect(card).toContainText('No token is set');
  await field.press('End');
  await field.press('x');
  await expect(card.getByRole('alert')).toBeEmpty();
});

test('Hugging Face, the server and the disk can fail', async ({ page }) => {
  await open(page, '#/settings', 'hf-down');
  const card = page.getByTestId('token');
  await card.getByRole('button', { name: 'Replace' }).click();
  await card.getByLabel('New access token').fill(SECRET);
  await card.getByRole('button', { name: 'Save token' }).click();
  await expect(card.getByRole('alert')).toContainText('Hugging Face is not reachable');
  await expect(card.getByRole('alert')).toContainText('Nothing was saved.');
  await expect(card).toContainText('Signed in as ada-l');

  await open(page, '#/settings', 'token-remove-fail');
  await card.getByRole('button', { name: 'Remove' }).click();
  await page.getByRole('button', { name: 'Remove token' }).click();
  await expect(card.getByRole('alert')).toContainText('Read-only file system');
  await expect(card).toContainText('Signed in as ada-l');

  await open(page, '#/settings', 'no-token');
  await card.getByLabel('Access token').fill(SECRET);
  await mock(page, (world) => world.drop());
  await card.getByRole('button', { name: 'Save token' }).click();
  await expect(card.getByRole('alert')).toContainText('The HGDS server does not answer');
});

test('a lost answer: the token was saved, so the typed one is forgotten', async ({ page }) => {
  await open(page, '#/settings', 'no-token');
  const card = page.getByTestId('token');
  await card.getByLabel('Access token').fill(SECRET);
  await mock(page, (world) => world.lose('PUT /token'));
  await page.keyboard.press('Enter');
  await expect(card).toContainText('Signed in as grace-h');
  await expect(card.getByRole('button', { name: 'Replace' })).toBeFocused();
  await expect(card.getByRole('alert')).toBeEmpty();
  await expect(page.getByTestId('announcer')).toContainText('You are signed in to Hugging Face as grace-h.');
  expect(await holds(page, SECRET)).toBe(false);
  await card.getByRole('button', { name: 'Replace' }).click();
  await expect(card.getByLabel('New access token')).toHaveValue('');
});

test('a lost answer while a token is replaced: the new user tells that it was saved', async ({ page }) => {
  await open(page, '#/settings');
  const card = page.getByTestId('token');
  await card.getByRole('button', { name: 'Replace' }).click();
  await card.getByLabel('New access token').fill(SECRET);
  await mock(page, (world) => world.lose('PUT /token'));
  await page.keyboard.press('Enter');
  await expect(card).toContainText('Signed in as grace-h');
  await expect(card.getByLabel('New access token')).toBeHidden();
  await expect(card.getByRole('button', { name: 'Replace' })).toBeFocused();
  expect(await holds(page, SECRET)).toBe(false);
});

test('a lost answer, and the settings do not load: the token is forgotten when they do', async ({ page }) => {
  await open(page, '#/settings', 'no-token');
  const card = page.getByTestId('token');
  await card.getByLabel('Access token').fill(SECRET);
  await mock(page, (world) => { world.lose('PUT /token'); world.lose('GET /settings'); });
  await page.keyboard.press('Enter');
  await expect(card.getByRole('alert')).toContainText('The HGDS server does not answer');
  await expect(card.getByLabel('Access token')).toHaveValue(SECRET);
  // Another change on this page answers with all settings. The focus does not jump to the token.
  await page.getByRole('radio', { name: '2', exact: true }).check();
  await expect(card).toContainText('Signed in as grace-h');
  await expect(card.getByRole('button', { name: 'Replace' })).not.toBeFocused();
  expect(await holds(page, SECRET)).toBe(false);
  await expect(card.getByRole('alert')).toBeEmpty();
});

test('while a token is checked it cannot be sent twice', async ({ page }) => {
  await open(page, '#/settings', 'no-token');
  const card = page.getByTestId('token');
  await card.getByLabel('Access token').fill(SECRET);
  await mock(page, (world) => world.hold('PUT /token'));
  await page.keyboard.press('Enter');
  await expect(card.getByRole('button', { name: 'Checking with Hugging Face' })).toBeDisabled();
  await page.keyboard.press('Enter');
  await expect.poll(() => mock(page, (world) => world.held('PUT /token'))).toBe(1);
  await mock(page, (world) => world.release('PUT /token'));
  await expect(card).toContainText('Signed in as grace-h');
  expect((await mock(page, (world) => world.requests)).filter((item) => item.path === '/token')).toHaveLength(1);
});

test('an older server does not tell the source', async ({ page }) => {
  await open(page, '#/settings', 'old-server');
  const card = page.getByTestId('token');
  await expect(card).toContainText('A token is set');
  await expect(card.getByRole('button', { name: 'Remove' })).toHaveCount(0);
});

test('a link leads to the section and moves the focus there', async ({ page }) => {
  await open(page, '#/model/meridian-ai/Solstice-70B', 'gated');
  await page.getByRole('link', { name: 'Add a token' }).click();
  const heading = page.getByRole('heading', { name: 'Hugging Face token' });
  await expect(heading).toBeFocused();
  await expect(heading).toBeInViewport();
});
