import { readFile } from 'node:fs/promises';
import { addSmall, expect, expectInLibrary, expectSaved, hero, overflow, progress, signIn, test } from './fixtures';

const MODEL = 'acme/slow';
const BIG = 4_000_000;

test('a download shows its progress over the stream and ends with the same bytes', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  await hgds.ready();
  const model = hub.add(MODEL, { 'config.json': '{"a":1}', 'empty.txt': '', 'sub/dir/model.safetensors': BIG, 'ünï cødé.txt': 'text' });
  hub.speed = 1_000_000;
  await signIn(page, server, `#/model/${MODEL}`);
  await page.getByRole('radio', { name: /All files/ }).check();
  const polls: string[] = [];
  page.on('request', (request) => {
    if (/\/api\/jobs$/.test(request.url()) && request.method() === 'GET') polls.push(request.url());
  });
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  await expect(page.getByTestId('announcer')).toContainText('was added');
  await page.getByRole('link', { name: /already in Downloads/ }).click();

  const seen = new Set<number>();
  await expect(hero(page)).toBeVisible();
  await expect(hero(page)).toContainText('model.safetensors');
  await expect
    .poll(
      async () => {
        if (await hero(page).isVisible()) seen.add(await progress(page, MODEL).catch(() => 0));
        return seen.size;
      },
      { intervals: [150], timeout: 20_000 },
    )
    .toBeGreaterThan(4);
  await expect(page.getByTestId('total-speed')).toContainText(/[1-9].*[KM]B\/s/);
  await expect(page).toHaveTitle(/^\d+% · Downloads · HGDS$/);
  await expect(page.getByTestId('announcer')).toHaveText(`${MODEL} is downloaded.`, { timeout: 30_000 });
  expect(polls).toEqual([]);
  await expectInLibrary(page, MODEL);
  await expectSaved(server, model);
  expect(await server.list('.hgds')).toEqual([]);
  // The signed CDN address is used once per transfer and never with a token.
  expect(hub.log.some((item) => item.origin === 'cdn' && item.token === null)).toBe(true);
});

test('pause and resume continue the same file', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  const call = await hgds.ready();
  const model = hub.add(MODEL, { 'model.safetensors': BIG });
  hub.speed = 800_000;
  await call('POST', '/jobs', { model_id: MODEL });
  await signIn(page, server, '#/downloads');
  await expect.poll(() => progress(page, MODEL), { timeout: 20_000 }).toBeGreaterThan(25);
  await page.getByRole('button', { name: `Pause ${MODEL}` }).click();
  const paused = page.getByTestId('job-paused');
  await expect(paused).toBeVisible();
  await expect.poll(() => hub.transfers).toBe(0);
  const before = await paused.textContent();
  await page.reload();
  await expect(paused).toHaveText(before!);
  hub.speed = null;
  await page.getByRole('button', { name: `Resume ${MODEL}` }).click();
  await expectInLibrary(page, MODEL);
  await expectSaved(server, model);
  const ranges = hub.log.filter((item) => item.origin === 'cdn').map((item) => Number(/bytes=(\d+)-/.exec(item.range ?? '')?.[1] ?? 0));
  expect(ranges[0]).toBe(0);
  expect(ranges.at(-1)).toBeGreaterThan(BIG / 5);
});

test('a failure is explained, and retry ends the job', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  const call = await hgds.ready();
  const model = addSmall(hub, MODEL);
  hub.fail = { ...hub.fail, resolve: 403, match: 'model-00002' };
  await call('POST', '/jobs', { model_id: MODEL });
  await signIn(page, server, '#/downloads');
  const failed = page.getByTestId('job-failed');
  await expect(failed).toContainText('Hugging Face refused access');
  await failed.getByRole('button', { name: /7 files/ }).click();
  await expect(failed.getByTestId('job-files').getByRole('listitem').first()).toContainText('model-00002-of-00002.safetensors');
  await expect(failed.getByTestId('job-files').getByRole('listitem').first()).toContainText('Failed');
  hub.heal();
  await page.getByRole('button', { name: `Retry ${MODEL}` }).click();
  await expectInLibrary(page, MODEL);
  await expectSaved(server, model);
});

test('wrong bytes never reach the model folder', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  const call = await hgds.ready();
  const model = hub.add(MODEL, { 'model.safetensors': 300_000, 'config.json': '{}' });
  hub.fail.corrupt = true;
  await call('POST', '/jobs', { model_id: MODEL });
  await signIn(page, server, '#/downloads');
  await expect(page.getByTestId('job-failed')).toContainText('A file was damaged', { timeout: 30_000 });
  expect(await server.exists(`${MODEL}/model.safetensors`)).toBe(false);
  hub.heal();
  await page.getByRole('button', { name: `Retry ${MODEL}` }).click();
  await expectInLibrary(page, MODEL);
  await expectSaved(server, model);
});

test('a dropped connection and a rate limit are waits, not failures', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  const call = await hgds.ready();
  const model = hub.add(MODEL, { 'model.safetensors': 2_000_000 });
  hub.speed = 1_000_000;
  hub.fail.drop = 300_000;
  await call('POST', '/jobs', { model_id: MODEL });
  await signIn(page, server, '#/downloads');
  await expect(hero(page)).toContainText('Connection problem', { timeout: 20_000 });
  hub.heal();
  hub.fail.resolve = 429;
  await expect(hero(page)).toContainText('Hugging Face asked us to slow down', { timeout: 20_000 });
  hub.heal();
  await expectInLibrary(page, MODEL);
  await expectSaved(server, model);
});

test('cancel deletes the unfinished files and keeps the finished ones', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  const call = await hgds.ready();
  const model = hub.add(MODEL, { 'config.json': '{"keep":true}', 'model.safetensors': BIG });
  hub.speed = 400_000;
  const job = await call('POST', '/jobs', { model_id: MODEL });
  await signIn(page, server, '#/downloads');
  await expect.poll(() => progress(page, MODEL), { timeout: 20_000 }).toBeGreaterThan(5);
  expect(await server.list('.hgds')).toEqual([job.id]);
  await page.getByRole('button', { name: `Cancel ${MODEL}` }).click();
  const dialog = page.getByRole('alertdialog', { name: 'Cancel this download?' });
  await expect(dialog).toContainText('deletes the unfinished files');
  await expect(dialog).toContainText('The 1 finished file stays in its folder:');
  await expect(dialog).toContainText(`${server.models}/${MODEL}`);
  await dialog.getByRole('button', { name: 'Cancel download' }).click();
  await expect(page.getByTestId('job-cancelled')).toBeVisible();
  await expect.poll(() => server.list('.hgds'), { timeout: 20_000 }).toEqual([]);
  await expectSaved(server, model, ['config.json']);
  expect(hub.transfers).toBe(0);
  // The same model can start again. The finished file is found.
  hub.speed = null;
  await page.goto(`${server.url}/#/model/${MODEL}`);
  await page.getByRole('radio', { name: /All files/ }).check();
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  await expectInLibrary(page, MODEL);
  await expectSaved(server, model);
});

test('a second download of a running model is refused and leads to the first', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  const call = await hgds.ready();
  hub.add(MODEL, { 'model.safetensors': BIG });
  hub.speed = 200_000;
  await call('POST', '/jobs', { model_id: MODEL });
  await signIn(page, server, `#/model/${MODEL}`);
  await expect(page.getByText('This model is already in Downloads', { exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  const alert = page.getByTestId('download-bar').getByRole('alert');
  await expect(alert).toContainText('Only one download can write to the same folder.');
  await alert.getByRole('link', { name: 'Go to that download' }).click();
  await expect(hero(page)).toBeFocused();
});

test('a failed job that blocks a new one is explained', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  const call = await hgds.ready();
  const model = hub.add(MODEL, { 'model.safetensors': 200_000 });
  for (let i = 0; i < 6; i += 1) {
    hub.add(`acme/queue-${i}`, { 'model.safetensors': 200_000 });
  }
  hub.fail = { ...hub.fail, resolve: 404 };
  await call('POST', '/jobs', { model_id: MODEL });
  for (let i = 0; i < 6; i += 1) await call('POST', '/jobs', { model_id: `acme/queue-${i}` });
  await signIn(page, server, `#/model/${MODEL}`);
  await expect(page.getByText('The last download of this model failed', { exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  const alert = page.getByTestId('download-bar').getByRole('alert');
  await expect(alert).toContainText('The last download of this model failed, and it is still in Downloads.');
  for (const width of [360, 768, 1280]) {
    await page.setViewportSize({ width, height: 860 });
    expect(await overflow(page)).toBeLessThanOrEqual(0);
  }
  await alert.getByRole('link', { name: 'Go to that download' }).click();
  const job = page.getByRole('article', { name: MODEL });
  await expect(job).toBeFocused();
  await expect(job).toBeInViewport();
  hub.heal();
  await job.getByRole('button', { name: `Retry ${MODEL}` }).click();
  await expectInLibrary(page, MODEL);
  await expectSaved(server, model);
});

test('remove a failed job, then download again', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  const call = await hgds.ready();
  const model = hub.add(MODEL, { 'model.safetensors': 200_000 });
  hub.fail.resolve = 404;
  await call('POST', '/jobs', { model_id: MODEL });
  await signIn(page, server, '#/downloads');
  await page.getByRole('button', { name: `Remove ${MODEL}` }).click();
  await page.getByRole('alertdialog').getByRole('button', { name: 'Remove' }).click();
  await expect(page.getByRole('heading', { name: 'Nothing is downloading' })).toBeVisible();
  await expect.poll(() => server.list('.hgds')).toEqual([]);
  hub.heal();
  await page.goto(`${server.url}/#/model/${MODEL}`);
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  await expectInLibrary(page, MODEL);
  await expectSaved(server, model);
});

test('delete from the library deletes the files', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  const call = await hgds.ready();
  const model = addSmall(hub, MODEL);
  await call('POST', '/jobs', { model_id: MODEL });
  await signIn(page, server, '#/library');
  const trash = page.getByRole('button', { name: `Delete ${MODEL} and its files` });
  await expect(trash).toBeVisible();
  await expectSaved(server, model);
  await trash.click();
  await expect(page.getByRole('alertdialog')).toContainText(`${server.models}/${MODEL}`);
  await page.getByRole('button', { name: 'Delete files' }).click();
  await expect(page.getByTestId('announcer')).toContainText(`${MODEL} is deleted`);
  await expect(page.getByRole('heading', { name: 'Your library is empty' })).toBeVisible();
  for (const file of model.files) expect(await server.exists(`${MODEL}/${file.path}`), file.path).toBe(false);
  await page.reload();
  await expect(page.getByRole('heading', { name: 'Your library is empty' })).toBeVisible();
});

test('very small models never stay in a wrong state', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  await hgds.ready();
  for (let i = 0; i < 2; i += 1) hub.add(`acme/tiny-${i}`, { 'model.safetensors': 50 });
  await signIn(page, server);
  // The answer to the click is slow, so the events about the finished job come first.
  await page.route('**/api/jobs', async (route) => {
    const answer = await route.fetch();
    await new Promise((next) => setTimeout(next, 1500));
    await route.fulfill({ response: answer });
  });
  for (let i = 0; i < 2; i += 1) {
    await page.goto(`${server.url}/#/model/acme/tiny-${i}`);
    await page.getByRole('button', { name: 'Download', exact: true }).click();
    await expect(page.getByText(`acme/tiny-${i} was added to Downloads.`).first()).toBeVisible();
    await expect(page.getByText('This model is in your library')).toBeVisible();
  }
  await page.goto(`${server.url}/#/downloads`);
  await expect(page.getByRole('heading', { name: 'Nothing is downloading' })).toBeVisible();
});

test('download from the library to this computer, without a login', async ({ page, hgds, playwright }) => {
  const { server, hub } = hgds;
  const call = await hgds.ready();
  const model = addSmall(hub, MODEL);
  await call('POST', '/jobs', { model_id: MODEL });
  await signIn(page, server, '#/library');
  await page.getByRole('button', { name: `Download ${MODEL} to this computer` }).click();
  const dialog = page.getByRole('dialog');
  const button = dialog.getByRole('link', { name: 'Download' });
  await expect(button).toBeVisible();
  const [download] = await Promise.all([page.waitForEvent('download'), button.click()]);
  expect(download.suggestedFilename()).toBe(`${MODEL.replace('/', '--')}.tar`);
  // One character for each byte.
  const text = (data: unknown) => new TextDecoder('latin1').decode(data as Uint8Array);
  const saved = text(await readFile(await download.path()));
  for (const file of model.files) expect(saved.includes(text(file.data)), file.path).toBe(true);

  const other = await playwright.request.newContext();
  const part = await other.get((await button.getAttribute('href'))!, { headers: { Range: 'bytes=1000-1999' } });
  expect(part.status()).toBe(206);
  expect(text(await part.body()) === saved.slice(1000, 2000)).toBe(true);
  await other.dispose();
});

test('measure the free space now', async ({ page, hgds }) => {
  await hgds.ready();
  await signIn(page, hgds.server, '#/library');
  const answer = page.waitForResponse((response) => response.url().endsWith('/api/storage/refresh'));
  await page.getByRole('banner').getByRole('button', { name: /free space/i }).click();
  expect((await answer).status()).toBe(200);
  await expect(page.getByTestId('announcer')).toContainText('Free space: ');
});
