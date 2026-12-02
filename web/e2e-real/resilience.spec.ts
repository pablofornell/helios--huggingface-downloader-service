import { expect, expectInLibrary, expectSaved, hero, login, otherBrowser, progress, signIn, test } from './fixtures';

const MODEL = 'acme/slow';
const BIG = 4_000_000;

test('server stopped and started: offline, sign in again, the download continues', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  const call = await hgds.ready();
  const model = hub.add(MODEL, { 'model.safetensors': BIG, 'config.json': '{}' });
  hub.speed = 400_000;
  await call('POST', '/jobs', { model_id: MODEL });
  await signIn(page, server, '#/downloads');
  await expect.poll(() => progress(page, MODEL), { timeout: 20_000 }).toBeGreaterThan(20);

  expect(await server.stop()).toBeLessThan(8000);
  await expect(page.getByText('No connection to the server')).toBeVisible();
  await expect(hero(page)).toBeVisible();
  await page.getByRole('button', { name: `Pause ${MODEL}` }).click();
  await expect(page.getByText('The HGDS server does not answer', { exact: true })).toBeVisible();
  await page.reload().catch(() => undefined); // The page itself cannot load now.

  await server.start();
  await page.goto(`${server.url}/#/downloads`);
  await expect(page.getByLabel('Password', { exact: true })).toBeVisible();
  hub.speed = null;
  await login(page);
  await expectInLibrary(page, MODEL);
  await expectSaved(server, model);
  const last = hub.log.filter((item) => item.origin === 'cdn').at(-1)!;
  expect(Number(/bytes=(\d+)-/.exec(last.range ?? '')?.[1])).toBeGreaterThan(BIG / 10);
});

test('an open page finds the restarted server by itself', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  const call = await hgds.ready();
  hub.add(MODEL, { 'model.safetensors': BIG });
  hub.speed = 200_000;
  await call('POST', '/jobs', { model_id: MODEL });
  await signIn(page, server, '#/downloads');
  await expect(hero(page)).toBeVisible();
  await server.stop();
  await expect(page.getByText('No connection to the server')).toBeVisible();
  await server.start();
  await expect(page.getByText('Your session ended.')).toBeVisible({ timeout: 30_000 });
  await login(page);
  await expect(page).toHaveURL(/#\/downloads$/);
  await expect(hero(page)).toBeVisible({ timeout: 20_000 });
  await expect(page.getByText('No connection to the server')).toBeHidden();
});

test('a page that opens while the server starts waits for it', async ({ page, hgds }) => {
  const { server } = hgds;
  await hgds.ready();
  await signIn(page, server);
  // Only the API is away, as behind a proxy.
  await page.route('**/api/**', (route) => route.abort());
  await page.reload();
  await expect(page.getByRole('heading', { name: 'The HGDS server does not answer' })).toBeVisible();
  await page.unroute('**/api/**');
  await expect(page.getByTestId('storage-pill')).toContainText('free', { timeout: 20_000 });
});

test('two browsers show the same progress and the same actions', async ({ page, hgds, browser }) => {
  const { server, hub } = hgds;
  await hgds.ready();
  hub.add(MODEL, { 'model.safetensors': BIG });
  hub.speed = 300_000;
  const other = await otherBrowser(browser, server, '#/downloads');
  await expect(other.getByRole('heading', { name: 'Nothing is downloading' })).toBeVisible();
  await signIn(page, server, `#/model/${MODEL}`);
  await page.getByRole('button', { name: 'Download', exact: true }).click();
  await page.getByRole('link', { name: 'Downloads', exact: false }).first().click();
  await expect(hero(other)).toBeVisible();
  await expect.poll(() => progress(other, MODEL), { timeout: 20_000 }).toBeGreaterThan(15);
  const [a, b] = await Promise.all([progress(page, MODEL), progress(other, MODEL)]);
  expect(Math.abs(a - b)).toBeLessThanOrEqual(12);

  await other.getByRole('button', { name: `Pause ${MODEL}` }).click();
  await expect(page.getByTestId('job-paused')).toBeVisible();
  // Both stand still now, so the numbers must be equal.
  await expect
    .poll(async () => (await page.getByTestId('job-paused').textContent()) === (await other.getByTestId('job-paused').textContent()))
    .toBe(true);
  await page.getByRole('button', { name: `Cancel ${MODEL}` }).click();
  await page.getByRole('button', { name: 'Cancel download' }).click();
  await expect(other.getByTestId('job-cancelled')).toBeVisible();
  await other.getByRole('button', { name: `Remove ${MODEL}` }).click();
  await other.getByRole('alertdialog').getByRole('button', { name: 'Remove' }).click();
  await expect(page.getByRole('heading', { name: 'Nothing is downloading' })).toBeVisible();
  await other.context().close();
});

test('the download goes on when the browser is closed', async ({ page, hgds, browser }) => {
  const { server, hub } = hgds;
  await hgds.ready();
  const model = hub.add(MODEL, { 'model.safetensors': 2_000_000 });
  hub.speed = 700_000;
  const other = await otherBrowser(browser, server, `#/model/${MODEL}`);
  await other.getByRole('button', { name: 'Download', exact: true }).click();
  await expect(other.getByText('This model is already in Downloads', { exact: true })).toBeVisible();
  await other.context().close();
  await expect.poll(() => server.exists(`${MODEL}/model.safetensors`), { timeout: 30_000 }).toBe(true);
  await expectSaved(server, model);
  await signIn(page, server, '#/library');
  await expect(page.getByTestId('library')).toContainText(MODEL);
});

test('a missing marker file makes the download wait, and it continues when it is back', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  const call = await hgds.ready();
  const model = hub.add(MODEL, { 'model.safetensors': 6_000_000 });
  hub.speed = 400_000;
  await call('POST', '/jobs', { model_id: MODEL });
  await signIn(page, server, '#/downloads');
  await expect.poll(() => progress(page, MODEL), { timeout: 20_000 }).toBeGreaterThan(5);

  await server.hideMarker();
  const waiting = page.getByTestId('job-queued');
  await expect(waiting).toContainText('Waiting for storage', { timeout: 40_000 });
  await expect(page.getByText('The download folder is not initialized', { exact: true })).toBeVisible({ timeout: 30_000 });
  await expect(page.getByTestId('storage-pill')).toContainText('Not ready');
  expect(await server.exists(`${MODEL}/model.safetensors`)).toBe(false);

  hub.speed = null;
  await server.restoreMarker();
  await expect(waiting).toBeHidden({ timeout: 40_000 });
  await expect(page.getByText('The download folder is not initialized', { exact: true })).toBeHidden({ timeout: 30_000 });
  await expectInLibrary(page, MODEL);
  await expectSaved(server, model);
});

test('a frozen server is seen as offline after 40 seconds, and the page comes back with it', async ({ page, hgds }) => {
  test.setTimeout(150_000);
  const { server, hub } = hgds;
  const call = await hgds.ready();
  hub.add(MODEL, { 'model.safetensors': BIG });
  await signIn(page, server, '#/downloads');
  await expect(page.getByRole('heading', { name: 'Nothing is downloading' })).toBeVisible();
  // A quiet but healthy server: only pings arrive, for longer than the limit.
  await page.waitForTimeout(48_000);
  await expect(page.getByText('No connection to the server')).toBeHidden();

  server.freeze();
  const begin = Date.now();
  await expect(page.getByText('No connection to the server')).toBeVisible({ timeout: 60_000 });
  expect(Date.now() - begin).toBeGreaterThan(20_000);
  server.thaw();
  // Slow enough that the download still runs when the page is back, which can take some 15 seconds.
  hub.speed = 80_000;
  await call('POST', '/jobs', { model_id: MODEL });
  await expect(page.getByText('No connection to the server')).toBeHidden({ timeout: 30_000 });
  await expect(hero(page)).toBeVisible();
});
