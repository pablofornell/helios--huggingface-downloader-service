// Screenshots of states that only a real server makes. Usage: node e2e-real/shots.mjs OUT_DIR
import { mkdir } from 'node:fs/promises';
import { join } from 'node:path';
import { chromium } from '@playwright/test';
import { startHub } from './hub.mjs';
import { makeServer, PASSWORD, setUp } from './server.mjs';

const out = process.argv[2] ?? 'shots-real';
const PORT = Number(process.env.HGDS_REAL_PORT ?? 18_700) + 12;
const VIEWS = [[1440, 'light'], [1440, 'dark'], [768, 'light'], [360, 'light'], [360, 'dark']];
const RUNNING = 'northwind/Aurora-30B-Instruct';
const FAILED = 'meridian-ai/Solstice-70B-Instruct-with-a-long-name';
await mkdir(out, { recursive: true });

const hub = await startHub({ port: PORT, cdnPort: PORT + 1 });
const server = await makeServer({ port: PORT + 2, hubBase: hub.base });
const browser = await chromium.launch({ executablePath: process.env.CHROMIUM_PATH || undefined });
const problems = [];
const pages = [];

async function each(name, run) {
  for (const { page, width, scheme } of pages) {
    const file = `${name}-${width}-${scheme}`;
    try {
      await run?.(page);
      await page.waitForTimeout(350);
      const over = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
      if (over > 0) problems.push(`${file}: overflows by ${over}px`);
      await page.screenshot({ path: join(out, `${file}.png`) });
    } catch (error) {
      problems.push(`${file}: ${String(error).split('\n').slice(0, 3).join(' ')}`);
    }
  }
}
const go = (page, hash) => page.goto(`${server.url}/${hash}`);
const login = async (page) => {
  await page.getByLabel('Password', { exact: true }).fill(PASSWORD);
  await page.keyboard.press('Enter');
};

try {
  await server.start();
  for (const [width, scheme] of VIEWS) {
    const context = await browser.newContext({
      viewport: { width, height: width < 500 ? 760 : 900 },
      colorScheme: scheme,
      reducedMotion: 'reduce',
      deviceScaleFactor: width < 500 ? 2 : 1,
      isMobile: width < 500,
      hasTouch: width < 500,
    });
    const page = await context.newPage();
    page.on('pageerror', (error) => problems.push(`${width}: ${error.message}`));
    page.on('console', (message) => /Content Security Policy/.test(message.text()) && problems.push(message.text()));
    await go(page, '');
    pages.push({ page, width, scheme });
  }
  const files = { 'README.md': '# Model\n', 'config.json': '{}', 'tokenizer.json': '{}', 'generation_config.json': '{}' };
  for (let i = 1; i <= 8; i += 1) files[`model-0000${i}-of-00008.safetensors`] = 3_000_000;
  hub.add(RUNNING, files, { tags: ['safetensors', 'license:apache-2.0'] });
  hub.add(FAILED, { 'model.safetensors': 1_000_000 }, { gated: 'manual', tags: ['safetensors'] });
  hub.add('lumen-labs/lumen-diffusion-xl', { 'model.safetensors': 2_000_000 }, { pipeline_tag: 'text-to-image' });
  hub.add('fjord/rerank-fjord-m', { 'model.safetensors': 300_000 });

  await each('first-run', async (page) => {
    await login(page);
    await page.getByTestId('models').waitFor();
  });
  await each('first-run-test', async (page) => {
    await go(page, '#/settings');
    await page.getByLabel('Folder path').fill(server.models);
    await page.getByRole('button', { name: 'Test', exact: true }).click();
    await page.getByTestId('test-result').scrollIntoViewIfNeeded();
  });
  await each('settings-refused', async (page) => {
    await page.getByLabel('Folder path').fill('/etc');
    await page.getByRole('button', { name: 'Test', exact: true }).click();
    await page.getByText('This path is not allowed').waitFor();
  });

  const call = await setUp(server);
  await call('POST', '/jobs', { model_id: 'fjord/rerank-fjord-m' });
  await call('POST', '/jobs', { model_id: FAILED });
  while ((await call('GET', '/jobs')).jobs.some((job) => job.state !== 'done' && job.state !== 'failed')) await new Promise((next) => setTimeout(next, 200));
  hub.speed = 60_000;
  await call('POST', '/jobs', { model_id: RUNNING });
  await call('POST', '/jobs', { model_id: 'lumen-labs/lumen-diffusion-xl' });
  await new Promise((next) => setTimeout(next, 8000));
  await each('downloads', async (page) => {
    await go(page, '#/downloads');
    await page.getByTestId('job-hero').waitFor();
    await page.waitForTimeout(1500);
  });
  await each('cancel', async (page) => {
    await page.getByRole('button', { name: `Cancel ${RUNNING}` }).click();
  });
  await each('duplicate-failed', async (page) => {
    await page.keyboard.press('Escape');
    await go(page, `#/model/${FAILED}`);
    await page.getByRole('button', { name: 'Download', exact: true }).click();
    await page.getByTestId('download-bar').getByRole('alert').waitFor();
  });
  await each('go-to-job', async (page) => {
    await page.getByTestId('download-bar').getByRole('link', { name: 'Go to that download' }).click();
  });
  await each('duplicate-running', async (page) => {
    await go(page, `#/model/${RUNNING}`);
    await page.getByRole('button', { name: 'Download', exact: true }).click();
    await page.getByTestId('download-bar').getByRole('alert').waitFor();
  });
  await each('toast', async (page) => {
    await go(page, '#/model/fjord/rerank-fjord-m');
    await page.getByRole('button', { name: 'Download', exact: true }).click();
    await page.getByText('was added to Downloads').first().waitFor();
    const job = (await call('GET', '/jobs')).jobs.find((item) => item.model_id === 'fjord/rerank-fjord-m' && item.state === 'queued');
    if (job) {
      await page.waitForTimeout(300);
      await page.screenshot({ path: join(out, 'toast-before.png') });
      await call('POST', `/jobs/${job.id}/cancel`);
      await call('DELETE', `/jobs/${job.id}`);
    }
  });
  for (const { page } of pages) await page.mouse.move(1, 1);
  await each('library', (page) => go(page, '#/library'));
  for (const { page } of pages) await go(page, '#/downloads');
  await server.hideMarker();
  await pages[0].page.getByText('The download folder is not initialized').waitFor({ timeout: 40_000 });
  await each('marker-missing');
  await server.stop();
  await pages[0].page.getByText('No connection to the server').waitFor();
  await each('offline');
  await server.start();
  await pages[0].page.getByText('Your session ended').waitFor({ timeout: 30_000 });
  await each('session-ended', (page) => page.getByText('Your session ended').waitFor({ timeout: 30_000 }));
} catch (error) {
  problems.push(String(error));
} finally {
  await browser.close();
  await server.cleanUp();
  await hub.stop();
}
console.log(problems.length ? problems.join('\n') : 'no problems');
process.exitCode = problems.length ? 1 : 0;
