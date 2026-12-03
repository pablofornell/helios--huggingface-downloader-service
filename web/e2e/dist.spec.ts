import { readdir, readFile } from 'node:fs/promises';
import { gzipSync } from 'node:zlib';
import { expect, test, type Page } from '@playwright/test';
import { holds } from './helpers';

// The real production build, with the real client, under the strict CSP.
const DIST = 'node_modules/.cache/hgds-e2e-dist';
const job = {
  id: 'j1', model_id: 'org/name', revision: 'main', commit: 'a'.repeat(40), root: '/mnt/models',
  destination: '/mnt/models/org/name', state: 'running', wait_reason: null, error: null,
  total_bytes: 1000, done_bytes: 400, speed_bps: 10, eta_seconds: 60, file_count: 1, files_done: 0,
  created_at: '2026-01-01T00:00:00Z', started_at: null, finished_at: null,
};
const files = [{ path: 'a.safetensors', size: 1000, done_bytes: 400, state: 'downloading', error: null }];
const storage = { state: 'ok', path: '/mnt/models', free_bytes: 5e11, total_bytes: 1e12, reserve_bytes: 5e9, message: null };
const settings = { download_path: '/mnt/models', parallel_files: 3, hf_token_set: true, hf_token_source: 'env', hf_user: null, allowed_roots: ['/mnt'], version: '9.9.9' };
const model = { id: 'org/name', author: 'org', downloads: 1, likes: 1, last_modified: null, pipeline_tag: null, library_name: null, tags: [], gated: false, private: false };
const profile = { first_name: '', last_name: '', email: '', date_of_birth: '', country: '', affiliation: '', job_title: '', website: '', intended_use: '', accept_terms: false, custom: [] };
const access = {
  id: 'org/name', form_id: 'f0'.repeat(32), gated: 'auto', status: 'none', heading: null, description: null, button: null, page_url: 'https://huggingface.co/org/name',
  prompt: '<img src="https://outside.example/x.png" onerror="alert(1)"><script>alert(1)</script>[Terms](https://outside.example/terms)',
  fields: [{ name: 'Name', type: 'text', options: [], value: '' }, { name: 'I agree', type: 'checkbox', options: [], value: false }],
};
const detail = { ...model, commit: 'b'.repeat(40), revision: 'main', license: null, total_size: 1000, files: [{ path: 'a.safetensors', size: 1000, lfs: true }] };

interface Seen {
  method: string;
  path: string;
  type: string | undefined;
  body: string | null;
}

async function backend(page: Page, options: { signedIn: boolean; stream?: string }) {
  const seen: Seen[] = [];
  let signedIn = options.signedIn;
  await page.route('**/api/**', async (route) => {
    const request = route.request();
    const url = new URL(request.url());
    const path = url.pathname.replace('/api', '');
    seen.push({ method: request.method(), path: path + url.search, type: request.headers()['content-type'], body: request.postData() });
    const json = (body: unknown, status = 200) => route.fulfill({ status, json: body as object });
    if (path === '/login') {
      signedIn = true;
      return route.fulfill({ status: 204 });
    }
    if (!signedIn) return json({ error: { code: 'unauthorized', message: 'x' } }, 401);
    if (path === '/events') {
      const send = (event: string, data: unknown) => `event: ${event}\ndata: ${JSON.stringify(data)}\n\n`;
      return route.fulfill({
        contentType: 'text/event-stream',
        body:
          ': hello\n\n' + send('snapshot', { jobs: [job], storage }) +
          send('job', { ...job, done_bytes: 500, files: [{ ...files[0], done_bytes: 500 }] }) +
          'event: job\ndata: not json\n\n' +
          send('storage', { ...storage, free_bytes: 4e11 }) + (options.stream ?? ''),
      });
    }
    if (path === '/settings') return json(settings);
    if (path === '/token') return json({ ...settings, hf_token_source: 'ui', hf_user: 'ada' });
    if (path === '/access-profile') return json(request.method() === 'PUT' ? request.postDataJSON() : profile);
    if (path === '/access') return json(request.method() === 'POST' ? { ...access, status: 'granted' } : access);
    if (path === '/storage') return json(storage);
    if (path === '/models') return json({ items: [model], next_cursor: null });
    if (path === '/model') return json(detail);
    if (path === '/jobs' && request.method() === 'POST') return json({ ...job, id: 'j2', model_id: 'org/name', state: 'queued', files }, 201);
    if (path === '/jobs') return json({ jobs: [job] });
    if (path === '/jobs/j1') return json({ ...job, files });
    if (path === '/jobs/j1/pause') return json({ ...job, state: 'paused' });
    return json({ error: { code: 'not_found', message: 'x' } }, 404);
  });
  return seen;
}

function watch(page: Page) {
  const problems: string[] = [];
  const outside: string[] = [];
  page.on('console', (message) => {
    if (/Content Security Policy|Refused to/i.test(message.text())) problems.push(message.text());
  });
  page.on('pageerror', (error) => problems.push(error.message));
  page.on('request', (request) => {
    if (new URL(request.url()).hostname !== 'localhost') outside.push(request.url());
  });
  return { problems, outside };
}

test('works under a strict CSP with no outside requests', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  const { problems, outside } = watch(page);
  const seen = await backend(page, { signedIn: false });
  await page.goto('/');
  await page.getByLabel('Password', { exact: true }).fill('secret');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('link', { name: 'org/name' })).toBeVisible();
  await expect(page.getByTestId('storage-pill')).toContainText(/[45]00 GB/);
  await page.getByRole('link', { name: 'org/name' }).click();
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  await expect(page.getByTestId('announcer')).toContainText('was added');
  await page.getByRole('link', { name: 'Downloads', exact: false }).first().click();
  await expect(page.getByTestId('job-hero')).toContainText('a.safetensors');
  await page.getByRole('button', { name: 'Pause org/name' }).first().click();
  await page.getByRole('button', { name: /^Cancel org\/name/ }).first().click();
  await page.keyboard.press('Escape');
  await page.keyboard.press('Control+k');
  await page.keyboard.press('Escape');
  await page.getByRole('link', { name: 'Library' }).first().click();
  await page.getByRole('link', { name: 'Settings', exact: true }).first().click();
  await expect(page.getByText('Version 9.9.9')).toBeVisible();

  expect(problems).toEqual([]);
  expect(outside).toEqual([]);
  // The contract: every non-GET request has a JSON body and content type.
  const writes = seen.filter((item) => item.method !== 'GET');
  expect(writes.map((item) => item.path)).toEqual(['/login', '/jobs', '/jobs/j1/pause']);
  for (const item of writes) expect(item.type).toBe('application/json');
  expect(JSON.parse(writes[1]!.body!)).toEqual({ model_id: 'org/name', revision: 'main', commit: 'b'.repeat(40), files: null });
  expect(JSON.parse(writes[2]!.body!)).toEqual({});
  expect(seen.some((item) => item.path === '/model?id=org%2Fname&revision=main')).toBe(true);
});

test('the token and the access form work under a strict CSP', async ({ page }) => {
  const { problems, outside } = watch(page);
  await page.addInitScript(() => localStorage.clear());
  const seen = await backend(page, { signedIn: true });
  await page.route('**/api/model?**', (route) => route.fulfill({ json: { ...detail, gated: true } }));
  await page.goto('/#/settings');
  await page.getByRole('button', { name: 'Use another token' }).click();
  await page.getByLabel('New access token').fill('hf_secret_value');
  await page.getByRole('button', { name: 'Save token' }).click();
  await expect(page.getByText('Signed in as ada')).toBeVisible();
  // The page with the field is still open.
  expect(await holds(page, 'hf_secret_value')).toBe(false);
  await page.getByLabel('First name').fill('Ada');
  await page.getByRole('button', { name: 'Save answers' }).click();
  await expect(page.getByTestId('announcer')).toContainText('Your answers are saved.');
  await page.goto('/#/model/org/name');
  await page.getByRole('button', { name: 'Request access' }).click();
  const dialog = page.getByRole('dialog', { name: 'Request access' });
  await expect(dialog.getByRole('link', { name: 'Terms' })).toHaveAttribute('href', 'https://outside.example/terms');
  await expect(dialog.locator('img, script')).toHaveCount(0);
  await dialog.getByRole('textbox', { name: 'Name' }).fill('Ada');
  await dialog.getByRole('checkbox').check();
  await dialog.getByRole('button', { name: 'Accept and send request' }).click();
  await expect(page.getByText('You have access to this model')).toBeVisible();

  expect(problems).toEqual([]);
  expect(outside).toEqual([]);
  const writes = seen.filter((item) => item.method !== 'GET');
  expect(writes.map((item) => [item.method, item.path, JSON.parse(item.body!)])).toEqual([
    ['PUT', '/token', { token: 'hf_secret_value' }],
    ['PUT', '/access-profile', { ...profile, first_name: 'Ada' }],
    ['POST', '/access', { id: 'org/name', form_id: access.form_id, answers: { Name: 'Ada', 'I agree': true } }],
  ]);
  for (const item of writes) expect(item.type).toBe('application/json');
  expect(await holds(page, 'hf_secret_value')).toBe(false);
});

test('fonts come from the server', async ({ page }) => {
  await backend(page, { signedIn: true });
  await page.goto('/');
  await expect(page.getByRole('link', { name: 'org/name' })).toBeVisible();
  const loaded = await page.evaluate(async () => {
    await document.fonts.ready;
    return [...document.fonts].filter((font) => font.status === 'loaded').map((font) => font.family.replaceAll('"', ''));
  });
  expect(loaded).toContain('Source Sans 3 Variable');
  expect(loaded).toContain('IBM Plex Mono');
});

test('the theme is set before the app starts', async ({ page }) => {
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.route('**/assets/*.js', (route) => route.abort());
  await page.goto('/');
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
});

test('a 401 on the event stream leads to login', async ({ page }) => {
  await backend(page, { signedIn: true });
  await page.goto('/#/downloads');
  await expect(page.getByTestId('job-hero')).toBeVisible();
  await page.unroute('**/api/**');
  await backend(page, { signedIn: false });
  await expect(page.getByText('Your session ended.')).toBeVisible({ timeout: 20_000 });
});

test('the bundle is small and has no mock, no inline code and no {@html}', async () => {
  const assets = await readdir(`${DIST}/assets`);
  const scripts = assets.filter((name) => name.endsWith('.js'));
  expect(scripts).toHaveLength(1);
  const code = await readFile(`${DIST}/assets/${scripts[0]}`);
  expect(gzipSync(code).length).toBeLessThan(150 * 1024);
  for (const marker of ['Aurora-30B', '__mock', 'scenario', 'sunrise', 'VITE_MOCK']) {
    expect(code.toString(), marker).not.toContain(marker);
  }
  const html = await readFile(`${DIST}/index.html`, 'utf8');
  expect(html).not.toMatch(/<script(?![^>]*\bsrc=)/);
  expect(html).not.toMatch(/\sstyle=|<style/);
  const css = await readFile(`${DIST}/assets/${assets.find((name) => name.endsWith('.css'))}`, 'utf8');
  expect(css).not.toMatch(/url\(["']?(?:data:|https?:)/);
});
