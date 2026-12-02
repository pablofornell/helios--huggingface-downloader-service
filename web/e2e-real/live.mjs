// Manual check with the live Hugging Face. Not part of the tests.
// Usage: node e2e-real/live.mjs OUT_DIR   (set HF_TOKEN to use a token)
import { createHash } from 'node:crypto';
import { mkdir, readFile, readdir } from 'node:fs/promises';
import { join } from 'node:path';
import { chromium } from '@playwright/test';
import { makeServer, PASSWORD, setUp } from './server.mjs';

const out = process.argv[2] ?? 'shots-live';
const TINY = 'hf-internal-testing/tiny-random-gpt2';
const GATED = 'meta-llama/Llama-3.1-8B-Instruct';
const GGUF = 'bartowski/Meta-Llama-3.1-8B-Instruct-GGUF';
await mkdir(out, { recursive: true });

const server = await makeServer({ port: Number(process.env.HGDS_REAL_PORT ?? 18_700) + 14, token: process.env.HF_TOKEN });
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH || undefined });
const problems = [];
let step = '';

try {
  await server.start();
  const call = await setUp(server);

  async function visit(width, colorScheme, run) {
    const context = await browser.newContext({ viewport: { width, height: width < 500 ? 760 : 900 }, colorScheme, reducedMotion: 'reduce', deviceScaleFactor: width < 500 ? 2 : 1 });
    const page = await context.newPage();
    page.on('pageerror', (error) => problems.push(`${step}: ${error.message}`));
    page.on('console', (message) => {
      // The first request of a new browser answers 401. That is how the app learns to show the login.
      if (message.type() === 'error' && !/status of 401/.test(message.text())) problems.push(`${step}: ${message.text()}`);
    });
    const shot = async (name) => {
      const over = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
      if (over > 0) problems.push(`${name} at ${width}: overflows by ${over}px`);
      await page.screenshot({ path: join(out, `live-${name}-${width}-${colorScheme}.png`) });
    };
    const go = async (hash, ready) => {
      step = `${hash} at ${width}`;
      await page.goto(`${server.url}/${hash}`);
      await ready().waitFor({ timeout: 40_000 });
      await page.waitForTimeout(300);
    };
    await page.goto(server.url);
    await page.getByLabel('Password', { exact: true }).fill(PASSWORD);
    await page.keyboard.press('Enter');
    await run(page, shot, go);
    await context.close();
  }

  for (const [width, scheme] of [[1440, 'light'], [768, 'dark'], [360, 'light'], [360, 'dark']]) {
    await visit(width, scheme, async (page, shot, go) => {
      const card = () => page.getByTestId('models').getByRole('listitem').first();
      await go('#/', card);
      await shot('discover');
      await go('#/?q=qwen3&library=gguf&sort=downloads', card);
      const before = await page.getByTestId('models').getByRole('listitem').count();
      await page.getByRole('button', { name: 'Load more' }).click();
      await page.waitForFunction((n) => document.querySelectorAll('[data-testid=models] > li').length > n, before, { timeout: 40_000 });
      console.log(width, 'search:', before, 'then', await page.getByTestId('models').getByRole('listitem').count());
      await shot('search');
      await go(`#/model/${GATED}`, () => page.getByTestId('file-table'));
      await shot('gated');
      await go(`#/model/${GGUF}`, () => page.getByTestId('file-table'));
      console.log(width, 'gguf:', (await page.getByTestId('file-table').getByRole('checkbox').count()) - 1, 'files,', await page.getByRole('radio').count(), 'presets');
      await shot('gguf');
      await page.getByTestId('file-table').scrollIntoViewIfNeeded();
      await page.mouse.wheel(0, 500);
      await page.waitForTimeout(200);
      await shot('gguf-files');
      await go('#/model/gpt2', () => page.getByTestId('file-table'));
      await shot('old-name');
      await go(`#/model/${TINY}`, () => page.getByTestId('file-table'));
      await shot('tiny');
      if (width !== 1440) return;
      await page.getByRole('radio', { name: /All files/ }).check();
      await page.getByRole('button', { name: 'Download', exact: true }).click();
      await page.getByText('This model is in your library').waitFor({ timeout: 120_000 });
      await shot('tiny-done');
      await go(`#/model/${GATED}`, () => page.getByTestId('file-table'));
      await page.getByRole('button', { name: /^Download( anyway)?$/ }).click();
      await go('#/downloads', () => page.getByRole('article').first());
      await page.waitForTimeout(6000);
      await shot('gated-download');
    });
  }
  await visit(360, 'dark', async (page, shot, go) => {
    await go('#/library', () => page.getByTestId('library'));
    await shot('library');
    await go('#/downloads', () => page.getByRole('article').first());
    await shot('downloads');
  });

  // Compare the bytes on the disk with what the Hub says.
  const info = await fetch(`https://huggingface.co/api/models/${TINY}/revision/main?blobs=true`).then((answer) => answer.json());
  let good = 0;
  for (const file of info.siblings) {
    const data = await readFile(join(server.models, TINY, file.rfilename));
    const ok = file.lfs
      ? createHash('sha256').update(data).digest('hex') === file.lfs.sha256
      : createHash('sha1').update(`blob ${data.length}\0`).update(data).digest('hex') === file.blobId;
    if (ok) good += 1;
    else problems.push(`${file.rfilename} differs`);
  }
  console.log(`${TINY}: ${good} of ${info.siblings.length} files have the right hash`, await readdir(join(server.models, TINY)));
  console.log((await call('GET', '/jobs')).jobs.map((job) => `${job.model_id}: ${job.state} ${job.error?.code ?? ''} ${job.error?.message ?? ''}`).join('\n'));
} catch (error) {
  problems.push(`${step}: ${error}`);
} finally {
  await browser.close();
  await server.cleanUp();
}
console.log(problems.length ? problems.join('\n') : 'no problems');
process.exitCode = problems.length ? 1 : 0;
