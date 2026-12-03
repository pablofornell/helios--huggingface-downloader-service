import { holds } from '../e2e/helpers';
import { addSmall, expect, expectSaved, otherBrowser, signIn, test } from './fixtures';

test('first run: test, initialize and use a folder', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  const model = addSmall(hub);
  await signIn(page, server);
  await page.getByRole('link', { name: 'Set up the folder' }).click();
  await expect(page.getByText(`Use this folder or a folder below it: ${server.share}`)).toBeVisible();
  const path = page.getByLabel('Folder path');
  const test = page.getByRole('button', { name: 'Test', exact: true });
  const result = page.getByTestId('test-result');

  await path.fill('/etc');
  await test.click();
  await expect(page.getByText('This path is not allowed.')).toBeVisible();
  await path.fill('models');
  await test.click();
  await expect(page.getByText('This path is not valid.')).toBeVisible();
  await path.fill(`${server.share}/nothing`);
  await test.click();
  await expect(result).toContainText('The folder does not exist');
  await expect(result).toContainText('HGDS never creates it');

  // The server answers with the short form of the path.
  await path.fill(`${server.share}//./models/`);
  await test.click();
  await expect(result).toContainText('HGDS can write here');
  await expect(path).toHaveValue(server.models);
  await expect(result).toContainText('It is not a network file system');
  await expect(page.getByText('This folder is not on a network file system')).toBeVisible();

  await page.getByRole('button', { name: 'Initialize' }).click();
  await expect(page.getByRole('alertdialog')).toContainText(server.models);
  await page.getByRole('button', { name: 'Initialize folder' }).click();
  await expect(result).toContainText('It is initialized');
  expect(await server.exists('.hgds-root')).toBe(true);
  await page.getByRole('button', { name: 'Use this folder' }).click();
  await expect(page.getByText('This folder is in use')).toBeVisible();
  await expect(page.getByTestId('storage-pill')).toContainText('free');

  await page.goto(`${server.url}/#/model/${model.id}`);
  await page.getByRole('radio', { name: /All files/ }).check();
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  await expect(page.getByText('This model is in your library')).toBeVisible({ timeout: 30_000 });
  await expectSaved(server, model);
});

test('a folder that was never initialized cannot be used', async ({ page, hgds }) => {
  await hgds.ready();
  await hgds.server.makeFolder('other');
  await signIn(page, hgds.server, '#/settings');
  await page.getByLabel('Folder path').fill(`${hgds.server.share}/other`);
  await page.getByRole('button', { name: 'Test', exact: true }).click();
  await expect(page.getByTestId('test-result')).toContainText('It is not initialized yet');
  await expect(page.getByRole('button', { name: 'Use this folder' })).toBeHidden();
  await page.getByRole('button', { name: 'Initialize' }).click();
  await page.keyboard.press('Escape');
  await expect(page.getByTestId('test-result')).toContainText('It is not initialized yet');
});

test('the number of files at the same time reaches the engine and stays', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  await hgds.ready();
  hub.add('acme/many', Object.fromEntries(Array.from({ length: 6 }, (_, i) => [`part-${i}.safetensors`, 400_000])));
  hub.speed = 400_000;
  await signIn(page, server, '#/settings');
  await page.getByRole('radio', { name: '2', exact: true }).check();
  await expect(page.getByText('Saved. HGDS downloads 2 files at the same time.').first()).toBeVisible();
  await page.reload();
  await expect(page.getByRole('radio', { name: '2', exact: true })).toBeChecked();
  await page.goto(`${server.url}/#/model/acme/many`);
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  await expect(page.getByText('This model is in your library')).toBeVisible({ timeout: 30_000 });
  expect(hub.maxTransfers).toBe(2);
});

test('a new folder is for new downloads only, and other browsers see it', async ({ page, hgds, browser }) => {
  const { server, hub } = hgds;
  const call = await hgds.ready();
  const model = addSmall(hub);
  hub.add('acme/slow', { 'slow.safetensors': 3_000_000 });
  hub.speed = 300_000;
  await call('POST', '/jobs', { model_id: 'acme/slow' });
  const other = await otherBrowser(browser, server, `#/model/${model.id}`);
  await expect(other.getByTestId('download-bar')).toContainText(`${server.models}/${model.id}`);

  await server.makeFolder('second');
  await signIn(page, server, '#/settings');
  await page.getByLabel('Folder path').fill(`${server.share}/second`);
  await page.getByRole('button', { name: 'Test', exact: true }).click();
  await page.getByRole('button', { name: 'Initialize' }).click();
  await page.getByRole('button', { name: 'Initialize folder' }).click();
  await page.getByRole('button', { name: 'Use this folder' }).click();
  await expect(page.getByText('The download folder is saved.').first()).toBeVisible();

  await expect(other.getByTestId('download-bar')).toContainText(`${server.share}/second/${model.id}`);
  await page.goto(`${server.url}/#/downloads`);
  await expect(page.getByTestId('job-hero')).toContainText(`${server.models}/acme/slow`);
  await other.context().close();
});

test.describe('with a token', () => {
  test.use({ token: 'hf_test_token' });
  test('the token opens gated models and goes to the Hub only', async ({ page, hgds }) => {
    const { server, hub } = hgds;
    await hgds.ready();
    const model = hub.add('acme/gated', { 'model.safetensors': 200_000, 'config.json': '{}' }, { gated: 'manual' });
    await signIn(page, server, '#/settings');
    await expect(page.getByText('A token is set', { exact: true })).toBeVisible();
    await expect(page.getByTestId('token')).toContainText('From HF_TOKEN');
    expect(await holds(page, 'hf_test_token')).toBe(false);
    await page.goto(`${server.url}/#/model/acme/gated`);
    await expect(page.getByText('You have access to this model')).toBeVisible();
    await page.getByRole('button', { name: 'Download', exact: true }).click();
    await expect(page.getByText('This model is in your library')).toBeVisible({ timeout: 30_000 });
    await expectSaved(server, model);
    const tokens = (origin: string) => new Set(hub.log.filter((item) => item.origin === origin).map((item) => item.token));
    expect([...tokens('hub')]).toEqual(['Bearer hf_test_token']);
    expect([...tokens('cdn')]).toEqual([null]);
    expect(await holds(page, 'hf_test_token')).toBe(false);
  });
});
