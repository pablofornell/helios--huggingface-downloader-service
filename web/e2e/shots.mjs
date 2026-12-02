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

const screens = [
  ['login', 'login', ''],
  ['login-error', 'login', '', async (page) => { await page.getByLabel('Password', { exact: true }).fill('x'); await page.keyboard.press('Enter'); await page.getByText('not correct').waitFor(); }],
  ['login-limited', 'login-limited', '', async (page) => { await page.getByLabel('Password', { exact: true }).fill('x'); await page.keyboard.press('Enter'); await page.getByText('Too many').waitFor(); }],
  ['unreachable', 'server-down', ''],
  ['discover', 'default', '#/'],
  ['discover-filter', 'default', '#/?q=o&task=text-generation&library=safetensors'],
  ['discover-link', 'default', '#/', async (page) => page.getByLabel(/Search models/).last().fill('https://huggingface.co/datasets/foo/bar')],
  ['discover-ref', 'default', '#/', async (page) => page.getByLabel(/Search models/).last().fill('northwind/Aurora-30B-Instruct')],
  ['discover-empty', 'search-empty', '#/?q=zzz&library=gguf'],
  ['discover-error', 'hf-down', '#/'],
  ['discover-loading', 'slow', '#/'],
  ['first-run', 'first-run', '#/'],
  ['model', 'default', '#/model/northwind/Aurora-30B-Instruct'],
  ['model-gguf', 'default', ORION],
  ['model-full', 'full', ORION, async (page) => page.getByRole('radio', { name: 'All files' }).check()],
  ['model-gated', 'gated', '#/model/meridian-ai/Solstice-70B'],
  ['model-folders', 'empty', '#/model/lumen-labs/lumen-diffusion-xl'],
  ['model-long', 'empty', '#/model/halden/Kestrel-Coder-14B-Instruct-2611-with-a-very-long-model-name-for-layout-tests'],
  ['model-missing', 'default', '#/model/no/such?revision=x'],
  ['model-loading', 'slow', '#/model/northwind/Aurora-30B-Instruct'],
  ['downloads', 'default', '#/downloads'],
  ['downloads-waiting', 'waiting-storage', '#/downloads'],
  ['downloads-empty', 'empty', '#/downloads'],
  ['downloads-loading', 'slow', '#/downloads'],
  ['downloads-cancel', 'default', '#/downloads', click(/^Cancel northwind/)],
  ['library', 'default', '#/library'],
  ['library-remove', 'default', '#/library', click(/^Remove .* from history/)],
  ['library-empty', 'empty', '#/library'],
  ['settings', 'default', '#/settings', (page) => test(page, '/mnt/models')],
  ['settings-first', 'first-run', '#/settings', (page) => test(page, '/mnt/models')],
  ['settings-local', 'first-run', '#/settings', (page) => test(page, '/mnt/local')],
  ['settings-missing', 'no-token', '#/settings', (page) => test(page, '/mnt/missing')],
  ['settings-init', 'local-fs', '#/settings', async (page) => { await test(page, '/mnt/local'); await page.getByRole('button', { name: 'Initialize' }).click(); }],
  ['lost', 'lost', '#/downloads', (page) => page.getByText('No connection to the server').waitFor()],
  ['stalled', 'stalled', '#/'],
  ['palette', 'default', '#/downloads', async (page) => { await page.keyboard.press('Control+k'); }],
  ['palette-typed', 'default', '#/downloads', async (page) => { await page.keyboard.press('Control+k'); await page.keyboard.type('fjord/rerank-fjord-m'); }],
  ['not-found', 'default', '#/nothing'],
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
