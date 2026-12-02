import { expect, test } from '@playwright/test';
import { AURORA, mock, open, ORION } from './helpers';

test('shows facts and starts with safetensors', async ({ page }) => {
  await open(page, '#/model/northwind/Aurora-30B-Instruct', 'empty');
  const details = page.getByRole('complementary', { name: 'Details' });
  await expect(details).toContainText('apache-2.0');
  await expect(details).toContainText('2.4M');
  await expect(page.getByRole('radio', { name: /Safetensors only/ })).toBeChecked();
  await expect(page.getByLabel('Select tokenizer.json')).toBeChecked();
  await expect(page.getByLabel('Select original/consolidated.00.pth')).not.toBeChecked();
});

test('one GGUF quantization keeps config and projector, with all parts', async ({ page }) => {
  await open(page, ORION, 'empty');
  await expect(page.getByRole('radio', { name: /Q4_K_M/ })).toBeChecked();
  await expect(page.getByLabel('Select Orion-8B-Instruct-Q4_K_M.gguf')).toBeChecked();
  await expect(page.getByLabel('Select mmproj-Orion-8B-Instruct-f16.gguf')).toBeChecked();
  await expect(page.getByLabel('Select mmproj-Orion-8B-Instruct-Q8_0.gguf')).not.toBeChecked();
  await expect(page.getByLabel('Select imatrix.dat')).not.toBeChecked();
  await page.getByRole('radio', { name: /F16.*3 parts/ }).check();
  for (const n of [1, 2, 3]) {
    await expect(page.getByLabel(`Select f16/Orion-8B-Instruct-f16-0000${n}-of-00003.gguf`)).toBeChecked();
  }
  await expect(page.getByLabel('Select config.json')).toBeChecked();
  await expect(page.getByTestId('download-bar')).toContainText('17.0 GB');
});

test('files, folders and the custom selection', async ({ page }) => {
  await open(page, '#/model/lumen-labs/lumen-diffusion-xl', 'empty');
  const folder = page.getByLabel('Select folder text_encoder, 3 files');
  await expect(folder).not.toBeChecked();
  expect(await folder.evaluate((el: HTMLInputElement) => el.indeterminate)).toBe(true);
  await folder.check();
  await expect(page.getByLabel('Select text_encoder/model.onnx')).toBeChecked();
  await expect(page.getByText('Custom selection')).toBeVisible();
  await page.getByRole('button', { name: 'Close folder unet' }).click();
  await expect(page.getByLabel('Select unet/config.json')).toHaveCount(0);
  await page.getByLabel('Select all files').check();
  await expect(page.getByRole('radio', { name: /All files/ })).toBeChecked();
  await page.getByLabel('Select all files').uncheck();
  await expect(page.getByRole('button', { name: 'Download', exact: true })).toBeDisabled();
});

test('shift selects a range', async ({ page }) => {
  await open(page, ORION, 'empty');
  await page.getByLabel('Select all files').check();
  await page.getByLabel('Select all files').uncheck();
  await page.getByLabel('Select Orion-8B-Instruct-Q3_K_L.gguf').click();
  await page.getByLabel('Select Orion-8B-Instruct-Q4_K_M.gguf').click({ modifiers: ['Shift'] });
  await expect(page.getByText('4 of 21 files', { exact: false }).first()).toBeVisible();
});

test('filter and sort', async ({ page }) => {
  await open(page, ORION, 'empty');
  await page.getByLabel('Filter files').fill('q5');
  await expect(page.getByTestId('file-table').getByRole('checkbox')).toHaveCount(3);
  await page.getByLabel('Filter files').fill('nothing');
  await expect(page.getByText('No file matches this filter.')).toBeVisible();
  await page.getByLabel('Filter files').fill('');
  await page.getByRole('button', { name: 'Sort by Size' }).click();
  await expect(page.getByTestId('file-table').locator('th[aria-sort=descending]')).toHaveText(/Size/);
});

test('revision loads another commit', async ({ page }) => {
  await open(page, AURORA, 'empty');
  const commit = page.getByRole('complementary', { name: 'Details' }).locator('.font-mono');
  const before = await commit.textContent();
  await page.getByLabel('Revision').fill('v1.1');
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(/revision=v1\.1/);
  await expect(commit).not.toHaveText(before!);
  await page.getByLabel('Revision').fill('nope');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('heading', { name: 'Model or revision not found' })).toBeVisible();
  await page.getByRole('link', { name: 'Go to main' }).click();
  await expect(page.getByTestId('file-table')).toBeVisible();
});

test('download adds a job', async ({ page }) => {
  await open(page, AURORA, 'empty');
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  await expect(page.getByText('northwind/Aurora-30B-Instruct was added to Downloads.').first()).toBeVisible();
  await expect(page.getByTestId('announcer')).toContainText('was added');
  await page.getByRole('link', { name: /already in Downloads/ }).click();
  await expect(page.getByTestId('job-queued')).toHaveCount(1);
});

test('errors of a new download are explained in place', async ({ page }) => {
  await open(page, AURORA);
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  await expect(page.getByTestId('download-bar').getByRole('alert')).toContainText('Already in Downloads');
  await open(page, AURORA, 'no-space');
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  await expect(page.getByTestId('download-bar').getByRole('alert')).toContainText('Not enough free space');
});

test('warns when the selection does not fit', async ({ page }) => {
  await open(page, AURORA, 'full');
  await expect(page.getByTestId('space-text')).toContainText(/Needs .* more free space/);
  await expect(page.getByRole('button', { name: 'Download anyway' })).toBeEnabled();
});

test('without a folder the bar leads to settings', async ({ page }) => {
  await open(page, AURORA, 'first-run');
  await page.getByRole('link', { name: 'Set up storage' }).click();
  await expect(page.getByRole('heading', { name: 'Settings', level: 1 })).toBeVisible();
});

test('gated, forbidden, missing, empty and loading', async ({ page }) => {
  await open(page, '#/model/meridian-ai/Solstice-70B', 'gated');
  await expect(page.getByText('No Hugging Face token is set on the server')).toBeVisible();
  await open(page, '#/model/meridian-ai/Solstice-70B', 'empty');
  await expect(page.getByText('Your Hugging Face account must have access')).toBeVisible();
  await open(page, '#/model/a/b', 'hf-forbidden');
  await expect(page.getByRole('heading', { name: 'Hugging Face refused access' })).toBeVisible();
  await open(page, '#/model/a/b', 'default');
  await expect(page.getByRole('heading', { name: 'Model or revision not found' })).toBeVisible();
  await open(page, AURORA, 'no-files');
  await expect(page.getByText('This revision has no files.')).toBeVisible();
  await open(page, AURORA, 'slow');
  await expect(page.getByTestId('skeletons')).toBeVisible();
});

test('many files stay closed in folders', async ({ page }) => {
  await open(page, AURORA, 'many-files');
  await expect(page.getByTestId('file-table').getByRole('row')).toHaveCount(2);
  await page.getByLabel('Filter files').fill('chunk');
  await expect(page.getByRole('button', { name: /more rows/ })).toBeVisible();
});

test('a newer commit than the one in the library is shown', async ({ page }) => {
  await open(page, '#/model/fjord/rerank-fjord-m');
  await expect(page.getByText('You have files from this commit.')).toBeVisible();
  await open(page, '#/model/fjord/rerank-fjord-m?revision=v2');
  await expect(page.getByText('This revision is at a different commit.')).toBeVisible();
});

test('a download is fixed to the commit that the page shows', async ({ page }) => {
  await open(page, AURORA, 'empty');
  const shown = await page.getByRole('complementary', { name: 'Details' }).locator('.font-mono').textContent();
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  await expect(page.getByTestId('announcer')).toContainText('was added');
  const sent = (await mock(page, (world) => world.requests)).find((item) => item.method === 'POST' && item.path === '/jobs');
  expect(sent?.body?.commit).toMatch(/^[0-9a-f]{40}$/);
  expect(String(sent?.body?.commit).slice(0, 7)).toBe(shown);
  expect(sent?.body?.revision).toBe('main');
});

test('when no file is clearly the model, nothing is selected and the page says so', async ({ page }) => {
  await open(page, ORION, 'helpers-only');
  await expect(page.getByText('HGDS cannot tell which files you need')).toBeVisible();
  await expect(page.getByTestId('presets').getByRole('radio', { checked: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Download', exact: true })).toBeDisabled();
  await page.getByLabel('Select Orion-8B-LoRA.gguf').check();
  await expect(page.getByText('HGDS cannot tell which files you need')).toBeHidden();
  await expect(page.getByRole('button', { name: 'Download', exact: true })).toBeEnabled();
});

test('helper files are no choice of their own beside a model', async ({ page }) => {
  await open(page, ORION, 'helpers');
  await expect(page.getByRole('radio', { name: /Q4_K_M/ })).toHaveCount(1);
  await expect(page.getByRole('radio', { name: /Q4_K_M/ })).toBeChecked();
  await expect(page.getByTestId('quants')).not.toContainText('mtp');
  // A helper with the same quantization must not change the label of the model.
  await expect(page.getByTestId('quants').getByText('Q4_K_M', { exact: true })).toBeVisible();
  await expect(page.getByText('other helper files are in the file list below')).toBeVisible();
  await expect(page.getByLabel('Select mtp-Orion-8B-Q4_K_M.gguf')).not.toBeChecked();
});
