// Takes screenshots of every screen. Usage: node e2e/shots.mjs OUT_DIR [BASE_URL] [NAME_FILTER]
// Needs a mock dev server: VITE_MOCK=1 pnpm vite --port 5190 --strictPort
import { mkdir } from 'node:fs/promises';
import { chromium } from '@playwright/test';

const [out = 'shots', base = 'http://localhost:5190', only = ''] = process.argv.slice(2);
const ORION = '#/model/quantfield/Orion-8B-Instruct-GGUF';
const click = (name) => (page) => page.getByRole('button', { name }).first().click();
const test = async (page, path) => {
  await page.getByLabel('Folder path').fill(path);
  await page.getByRole('button', { name: 'Test', exact: true }).click();
  await page.getByTestId('test-result').waitFor();
};

const toPreview = (name) => async (page) => {
  await page.getByRole('link', { name: `Preview data of ${name}` }).click();
  await page.locator('[data-testid="row-range"], main h2').first().waitFor();
};
const screens = [
  ['login', 'login', ''],
  ['login-error', 'login', '', async (page) => { await page.getByLabel('Password', { exact: true }).fill('x'); await page.keyboard.press('Enter'); await page.getByText('not correct').waitFor(); }],
  ['login-limited', 'login-limited', '', async (page) => { await page.getByLabel('Password', { exact: true }).fill('x'); await page.keyboard.press('Enter'); await page.getByText('Too many').waitFor(); }],
  ['unreachable', 'server-down', ''],
  ['discover', 'default', '#/'],
  ['discover-filter', 'default', '#/?q=o&task=text-generation&library=safetensors'],
  ['discover-link', 'default', '#/', async (page) => page.getByLabel(/Search models/).last().fill('https://huggingface.co/spaces/foo/bar')],
  ['discover-ref', 'default', '#/', async (page) => page.getByLabel(/Search models/).last().fill('northwind/Aurora-30B-Instruct')],
  ['discover-datasets', 'datasets', '#/?kind=dataset'],
  ['discover-datasets-filter', 'datasets', '#/?kind=dataset&library=parquet&task=time-series-forecasting'],
  ['discover-datasets-empty', 'search-empty', '#/?kind=dataset&q=zzz'],
  ['discover-dataset-link', 'default', '#/', async (page) => page.getByLabel(/Search models/).last().fill('https://huggingface.co/datasets/marketlab/ticks-by-day/tree/main')],
  ['discover-empty', 'search-empty', '#/?q=zzz&library=gguf'],
  ['discover-error', 'hf-down', '#/'],
  ['discover-loading', 'slow', '#/'],
  ['first-run', 'first-run', '#/'],
  ['model', 'default', '#/model/northwind/Aurora-30B-Instruct'],
  ['model-gguf', 'default', ORION],
  ['model-full', 'full', ORION, async (page) => page.getByRole('radio', { name: 'All files' }).check()],
  ['model-gated', 'gated', '#/model/meridian-ai/Solstice-70B'],
  ['model-access', 'empty', '#/model/meridian-ai/Solstice-70B'],
  ['model-pending', 'access-pending', '#/model/meridian-ai/Solstice-70B'],
  ['model-rejected', 'access-rejected', '#/model/meridian-ai/Solstice-70B'],
  ['access-form', 'empty', '#/model/meridian-ai/Solstice-70B', click('Request access')],
  ['access-long', 'access-many', '#/model/meridian-ai/Solstice-70B', click('Request access')],
  ['model-folders', 'empty', '#/model/lumen-labs/lumen-diffusion-xl'],
  ['model-long', 'empty', '#/model/halden/Kestrel-Coder-14B-Instruct-2611-with-a-very-long-model-name-for-layout-tests'],
  ['model-missing', 'default', '#/model/no/such?revision=x'],
  ['model-loading', 'slow', '#/model/northwind/Aurora-30B-Instruct'],
  ['dataset-many', 'empty', '#/dataset/marketlab/ticks-by-day'],
  ['dataset-many-open', 'empty', '#/dataset/marketlab/ticks-by-day', async (page) => { await page.getByRole('button', { name: 'Open folder year=2007' }).click(); await page.getByRole('button', { name: 'Close folder year=2007' }).scrollIntoViewIfNeeded(); await page.mouse.wheel(0, 400); }],
  ['dataset-presets', 'empty', '#/dataset/northwind/instruct-mix-2'],
  ['dataset-gated', 'empty', '#/dataset/meridian-ai/solstice-prompts'],
  ['dataset-gated-form', 'empty', '#/dataset/meridian-ai/solstice-prompts', click('Request access')],
  ['dataset-terms-changed', 'access-ready', '#/dataset/meridian-ai/solstice-prompts', async (page) => { await click('Request access')(page); await page.evaluate(() => window.__mock.changeForm()); await page.getByRole('button', { name: 'Submit', exact: true }).click(); await page.getByText('Nothing was sent. Read').waitFor(); }],
  ['dataset-active', 'datasets', '#/dataset/marketlab/ticks-by-day'],
  ['dataset-library', 'datasets', '#/dataset/quiz-mini'],
  ['dataset-missing', 'default', '#/dataset/no/such'],
  ['dataset-loading', 'slow', '#/dataset/marketlab/ticks-by-day'],
  ['downloads-datasets', 'datasets', '#/downloads'],
  ['library-datasets', 'datasets', '#/library'],
  ['downloads', 'default', '#/downloads'],
  ['downloads-waiting', 'waiting-storage', '#/downloads'],
  ['downloads-empty', 'empty', '#/downloads'],
  ['downloads-loading', 'slow', '#/downloads'],
  ['downloads-cancel', 'default', '#/downloads', click(/^Cancel northwind/)],
  ['library', 'default', '#/library'],
  ['library-delete', 'default', '#/library', click(/^Delete .* and its files/)],
  ['library-delete-shared', 'twice', '#/library', click(/^Delete .* and its files/)],
  ['library-deleting', 'preview', '#/library', async (page) => { await page.evaluate(() => { for (const id of ['job-1', 'job-3']) window.__mock.work(`DELETE /jobs/${id}`); }); for (const name of ['northwind/instruct-mix-2', 'quiz-mini']) { await page.getByRole('button', { name: `Delete ${name} (dataset) and its files` }).click(); await page.getByRole('button', { name: 'Delete files' }).click(); } }],
  ['library-deleted', 'twice', '#/library', async (page) => { await click(/^Delete .* and its files/)(page); await page.getByRole('button', { name: 'Delete files' }).click(); await page.getByText('is deleted').first().waitFor(); }],
  ['library-delete-fail', 'delete-fail', '#/library', async (page) => { await click(/^Delete .* and its files/)(page); await page.getByRole('button', { name: 'Delete files' }).click(); await page.getByText('were not deleted').first().waitFor(); }],
  ['link-loading', 'default', '#/library', async (page) => { await page.evaluate(() => { for (let i = 1; i < 20; i += 1) window.__mock.work(`POST /jobs/job-${i}/link`); }); await click(/to this computer/)(page); }],
  ['link', 'default', '#/library', async (page) => { await click(/to this computer/)(page); await page.getByRole('link', { name: 'Download', exact: true }).last().waitFor(); }],
  ['link-one-file', 'one-file', '#/library', async (page) => { await click(/to this computer/)(page); await page.getByRole('link', { name: 'Download', exact: true }).last().waitFor(); }],
  ['link-fail', 'link-fail', '#/library', async (page) => { await click(/to this computer/)(page); await page.getByTestId('link-error').waitFor(); }],
  ['link-denied', 'link-denied', '#/library', async (page) => { await click(/to this computer/)(page); await page.getByTestId('link-error').waitFor(); }],
  ['storage-measuring', 'default', '#/settings', async (page) => { await page.evaluate(() => window.__mock.work('POST /storage/refresh')); await page.getByRole('main').getByRole('button', { name: 'Refresh the free space' }).click(); }],
  ['library-empty', 'empty', '#/library'],
  ['settings', 'default', '#/settings', (page) => test(page, '/mnt/models')],
  ['settings-first', 'first-run', '#/settings', (page) => test(page, '/mnt/models')],
  ['settings-local', 'first-run', '#/settings', (page) => test(page, '/mnt/local')],
  ['settings-missing', 'no-token', '#/settings', (page) => test(page, '/mnt/missing')],
  ['settings-init', 'local-fs', '#/settings', async (page) => { await test(page, '/mnt/local'); await page.getByRole('button', { name: 'Initialize' }).click(); }],
  ['settings-token', 'env-token', '#/settings?section=token'],
  ['settings-access', 'default', '#/settings?section=access'],
  ['lost', 'lost', '#/downloads', (page) => page.getByText('No connection to the server').waitFor()],
  ['stalled', 'stalled', '#/'],
  ['palette', 'default', '#/downloads', async (page) => { await page.keyboard.press('Control+k'); }],
  ['palette-typed', 'default', '#/downloads', async (page) => { await page.keyboard.press('Control+k'); await page.keyboard.type('fjord/rerank-fjord-m'); }],
  ['palette-dataset', 'datasets', '#/downloads', async (page) => { await page.keyboard.press('Control+k'); await page.keyboard.type('northwind/instruct-mix-2'); }],
  ['palette-unsupported', 'default', '#/downloads', async (page) => { await page.keyboard.press('Control+k'); await page.keyboard.type('https://huggingface.co/spaces/a/b'); }],
  ['not-found', 'default', '#/nothing'],
  ['preview', 'preview', '#/library', toPreview('northwind/instruct-mix-2 (dataset)')],
  ['preview-inspect', 'preview', '#/library', async (page) => { await toPreview('northwind/instruct-mix-2 (dataset)')(page); await page.getByRole('gridcell').nth(2).click(); }],
  ['preview-schema', 'preview', '#/library', async (page) => { await toPreview('northwind/instruct-mix-2 (dataset)')(page); await page.getByRole('tab', { name: /Schema/ }).click(); }],
  ['preview-paging', 'preview', '#/library', async (page) => { await toPreview('northwind/instruct-mix-2 (dataset)')(page); await page.evaluate(() => window.__mock.hang('/jobs/job-1/preview')); await page.getByRole('button', { name: 'Next page' }).click(); }],
  ['preview-files', 'preview', '#/library', async (page) => { await toPreview('marketlab/ticks-by-day (dataset)')(page); await page.getByTestId('file-picker').click(); }],
  ['preview-error', 'preview', '#/library', async (page) => { await toPreview('northwind/instruct-mix-2 (dataset)')(page); await page.getByTestId('file-picker').click(); await page.keyboard.type('legacy'); await page.keyboard.press('Enter'); await page.getByText(/magic bytes/).waitFor(); }],
  ['preview-none', 'preview', '#/library', toPreview('quiz-mini (dataset)')],
  ['preview-wide', 'preview', '#/library', async (page) => { await toPreview('northwind/instruct-mix-2 (dataset)')(page); await page.getByTestId('file-picker').click(); await page.keyboard.type('wide/'); await page.keyboard.press('Enter'); await page.getByText('Rows 1–50 of 500').waitFor(); await page.locator('td').first().click(); await page.keyboard.press('Escape'); await page.keyboard.press('End'); }],
  ['preview-loading', 'slow', '#/library/job-1/data'],
].filter(([name]) => !only || new RegExp(only).test(name));

await mkdir(out, { recursive: true });
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH || undefined });
const problems = [];
const jobs = [];
for (const width of (process.env.WIDTHS ?? '360,768,1440').split(',').map(Number)) {
  for (const scheme of (process.env.THEMES ?? 'light,dark').split(',')) {
    for (const screen of screens) jobs.push([width, scheme, screen]);
  }
}
async function worker() {
  for (let job = jobs.shift(); job; job = jobs.shift()) {
    const [width, colorScheme, [name, scenario, hash, act]] = job;
    const file = `${name}-${width}-${colorScheme}`;
    const context = await browser.newContext({
      viewport: { width, height: width < 500 ? 760 : 900 },
      colorScheme,
      reducedMotion: 'reduce',
      deviceScaleFactor: width < 500 ? 2 : 1,
      isMobile: width < 500,
      hasTouch: width < 500,
    });
    const page = await context.newPage();
    page.on('pageerror', (error) => problems.push(`${file}: ${error.message}`));
    page.on('console', (message) => message.type() === 'error' && problems.push(`${file}: ${message.text()}`));
    try {
      await page.goto(`${base}/?scenario=${scenario}${name === 'downloads' ? '' : '&freeze=1'}${hash}`);
      await page.waitForTimeout(name === 'downloads' ? 5000 : 500);
      await act?.(page);
      await page.waitForTimeout(350);
      const over = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
      if (over > 0) problems.push(`${file}: overflows by ${over}px`);
      await page.screenshot({ path: `${out}/${file}.png`, fullPage: process.env.FULL === '1' });
    } catch (error) {
      problems.push(`${file}: ${String(error).split('\n')[0]}`);
    }
    await context.close();
  }
}
await Promise.all([worker(), worker(), worker(), worker()]);
await browser.close();
console.log(problems.length ? problems.join('\n') : 'no problems');
