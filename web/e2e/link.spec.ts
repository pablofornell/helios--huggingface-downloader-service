import { expect, test, type Page } from '@playwright/test';
import { commands, fullLink } from '../src/lib/link';
import { mock, open, overflow } from './helpers';

const FJORD = 'fjord/rerank-fjord-m';
const TAR = 'fjord--rerank-fjord-m.tar';
const dialog = (page: Page) => page.getByRole('dialog', { name: 'Download to this computer' });
const button = (page: Page, name = FJORD) => page.getByRole('button', { name: `Download ${name} to this computer` });
/** Calls the mock for the link of a model. The id of its job depends on the scenario. */
async function world(page: Page, what: 'work' | 'finish' | 'hang', model = FJORD): Promise<void> {
  await expect(button(page, model)).toBeAttached();
  await page.evaluate(
    async ([what, model]) => {
      const { jobs } = (await (await fetch('/api/jobs')).json()) as { jobs: { id: string; model_id: string }[] };
      const path = `/jobs/${jobs.find((job) => job.model_id === model)!.id}/link`;
      const mock = (window as never as { __mock: Record<string, (request: string) => void> }).__mock;
      mock[what!]!(what === 'hang' ? path : `POST ${path}`);
    },
    [what, model],
  );
}

test('an archive: the link, the fastest way and how to unpack', async ({ page, context }) => {
  await context.grantPermissions(['clipboard-read', 'clipboard-write']);
  const clipboard = () => page.evaluate(() => navigator.clipboard.readText());
  await open(page, '#/library');
  await button(page).click();
  const box = dialog(page);
  await expect(box.getByTestId('link-name')).toHaveText(TAR);
  await expect(box).toContainText('16.8 GB · Archive with 14 files');
  const origin = new URL(page.url()).origin;
  const link = box.getByRole('link', { name: 'Download', exact: true });
  const url = (await link.getAttribute('href'))!;
  expect(url).toMatch(new RegExp(`^${origin}/api/download/[0-9a-f]{64}/${TAR}$`));
  await expect(link).toHaveAttribute('download', '');
  await expect(box).toContainText(/Anyone with this link can download it without a password until \w+ \d+, \d{4}/);

  const field = box.getByRole('textbox', { name: 'Link' });
  await expect(field).toHaveValue(url);
  await expect(field).toHaveJSProperty('readOnly', true);
  await box.getByRole('button', { name: 'Copy the link' }).click();
  await expect.poll(clipboard).toBe(url);
  await box.getByRole('button', { name: 'Copy the aria2 command' }).click();
  await expect.poll(clipboard).toBe(`aria2c -x 16 -s 16 -k 16M --file-allocation=none -o '${TAR}' '${url}'`);
  await box.getByRole('button', { name: 'Copy the unpack command' }).click();
  await expect.poll(clipboard).toBe(`tar -xf '${TAR}'`);

  await page.keyboard.press('Escape');
  await expect(box).toHaveCount(0);
  await expect(button(page)).toBeFocused();
});

// The mock has no files, so this shows only that the browser starts to download.
test('the button starts a download in the browser and stays on the page', async ({ page }) => {
  await open(page, '#/library');
  await button(page).click();
  const download = page.waitForEvent('download');
  await dialog(page).getByRole('link', { name: 'Download', exact: true }).click();
  expect((await download).suggestedFilename()).toBe(TAR);
  await expect(dialog(page)).toBeVisible();
});

test('one file comes as it is, without an archive', async ({ page }) => {
  await open(page, '#/library', 'one-file');
  await button(page, 'quantfield/Orion-8B-Instruct-GGUF').click();
  const box = dialog(page);
  await expect(box.getByTestId('link-name')).toHaveText('Orion-8B-Instruct-Q4_K_M.gguf');
  await expect(box).toContainText('4.92 GB · One file');
  await expect(box.getByRole('textbox', { name: 'aria2 command' })).toHaveValue(/-o 'Orion-8B-Instruct-Q4_K_M\.gguf' 'http/);
  await expect(box).not.toContainText('Unpack');
});

for (const width of [360, 1280]) {
  test(`the dialog keeps its size from loading to an error, a retry and the link at ${width}px`, async ({ page }) => {
    await page.setViewportSize({ width, height: 800 });
    await open(page, '#/library', 'link-fail');
    await world(page, 'work');
    await button(page).click();
    const box = dialog(page);
    const size = async () => (await box.boundingBox())!;
    await expect(box.getByRole('button', { name: 'Preparing the link' })).toBeDisabled();
    await expect(box.getByRole('status')).toHaveText('Preparing the link');
    await expect(box.getByRole('link')).toHaveCount(0);
    await page.waitForTimeout(250);
    const loading = await size();

    await world(page, 'finish');
    await expect(box.getByRole('alert')).toContainText('The files are not complete');
    await expect(box.getByRole('alert')).toContainText('model-00002-of-00004.safetensors is missing.');
    expect(await size()).toEqual(loading);
    // The keyboard stays in the dialog: the content behind the error cannot have the focus.
    for (let i = 0; i < 5; i += 1) {
      await page.keyboard.press('Tab');
      expect(await page.evaluate(() => Boolean(document.activeElement?.closest('dialog')))).toBe(true);
    }

    await mock(page, (world) => world.fail('link', false));
    await world(page, 'work');
    await box.getByRole('button', { name: 'Try again' }).click();
    await expect(box.getByRole('button', { name: 'Preparing the link' })).toBeVisible();
    await expect(box.getByRole('heading', { name: 'Download to this computer' })).toBeFocused();
    await world(page, 'finish');
    await expect(box.getByRole('link', { name: 'Download', exact: true })).toBeVisible();
    await expect(box.getByRole('status')).toHaveText('The link is ready.');
    expect(await size()).toEqual(loading);
    expect(loading.x).toBeGreaterThanOrEqual(0);
    expect(loading.x + loading.width).toBeLessThanOrEqual(width);
    expect(await overflow(page)).toBeLessThanOrEqual(0);
  });
}

test('an error shows the reason of the server, not a wrong guess', async ({ page }) => {
  await open(page, '#/library', 'link-denied');
  await button(page).click();
  const alert = dialog(page).getByRole('alert');
  await expect(alert).toContainText('The link was not made');
  await expect(alert).toContainText('Cannot read config.json: Permission denied (os error 13)');
  await expect(alert).not.toContainText('mounted');
});

test('closing the dialog drops the request without an error', async ({ page }) => {
  await open(page, '#/library');
  await world(page, 'hang');
  await button(page).click();
  await expect(dialog(page)).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(dialog(page)).toHaveCount(0);
  await page.waitForTimeout(300);
  await expect(page.getByRole('region', { name: 'Notifications' })).toBeEmpty();
});

test('a name with other characters never gets into a command', async ({ page }) => {
  await open(page, '#/library', 'odd-name');
  await button(page).click();
  const box = dialog(page);
  await expect(box.getByTestId('link-name')).toHaveText("it's odd.tar");
  await expect(box.getByRole('link', { name: 'Download', exact: true })).toBeVisible();
  await expect(box).toContainText('so HGDS shows no command for a terminal');
  await expect(box.getByRole('textbox')).toHaveCount(1);
});

test('links and commands', () => {
  const origin = 'http://nas.local:8750';
  const path = `/api/download/${'a'.repeat(64)}/Qwen--Qwen3-8B.tar`;
  const link = { path, name: 'Qwen--Qwen3-8B.tar', archive: true };
  expect(fullLink(path, origin)).toBe(origin + path);
  for (const bad of ['//evil.example/api/download/x', 'https://evil.example/api/download/x', '/api/download/../jobs', '/api/settings', 'javascript:alert(1)', '']) {
    expect(fullLink(bad, origin), bad).toBeNull();
  }
  expect(commands(link, origin)).toEqual({
    fastest: `aria2c -x 16 -s 16 -k 16M --file-allocation=none -o 'Qwen--Qwen3-8B.tar' '${origin}${path}'`,
    unpack: `tar -xf 'Qwen--Qwen3-8B.tar'`,
  });
  expect(commands({ ...link, archive: false }, origin)!.unpack).toBeNull();
  expect(commands(link, 'http://[fd00::1]:8750')).not.toBeNull();
  for (const name of ["a'; id; '", 'a b', 'a/b', '..', '.', '', 'a\n', 'é.tar', '$(id)']) {
    expect(commands({ ...link, name }, origin), name).toBeNull();
  }
  expect(commands({ ...link, path: `${path}';id;'` }, origin)).toBeNull();
});
