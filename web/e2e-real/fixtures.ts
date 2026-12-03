import { test as base, expect, type Browser, type BrowserContext, type Locator, type Page } from '@playwright/test';
import { startHub, type Hub, type HubModel } from './hub.mjs';
import { makeServer, PASSWORD, setUp, type Call, type Server } from './server.mjs';

export const PORTS = Number(process.env.HGDS_REAL_PORT ?? 18_700);

/** One test has its own hub, server and folders. */
export interface Hgds {
  hub: Hub;
  server: Server;
  /** Starts a server with a download folder that is ready. */
  ready(): Promise<Call>;
}

interface Options {
  /** HF_TOKEN of the server. */
  token: string | undefined;
}

export const test = base.extend<Options & { hgds: Hgds; watched: void }>({
  token: [undefined, { option: true }],

  hgds: async ({ token }, use, info) => {
    const port = PORTS + info.parallelIndex * 3;
    const hub = await startHub({ port, cdnPort: port + 1 });
    const server = await makeServer({ port: port + 2, hubBase: hub.base, token });
    try {
      await server.start();
      await use({ hub, server, ready: () => setUp(server) });
      if (info.status !== info.expectedStatus) await info.attach('server.log', { body: server.log() });
    } finally {
      await server.cleanUp();
      await hub.stop();
    }
  },

  // The strict CSP of the real server holds on every page of every test.
  watched: [
    async ({ context }, use) => {
      const problems = watch(context);
      await use();
      expect(problems).toEqual([]);
    },
    { auto: true },
  ],
});

export { expect };

export function watch(context: BrowserContext): string[] {
  const problems: string[] = [];
  const onPage = (page: Page) => {
    page.on('console', (message) => {
      if (/Content Security Policy|Refused to/i.test(message.text())) problems.push(message.text());
    });
    page.on('pageerror', (error) => problems.push(error.message));
    page.on('request', (request) => {
      if (new URL(request.url()).hostname !== '127.0.0.1') problems.push(`outside: ${request.url()}`);
    });
  };
  context.pages().forEach(onPage);
  context.on('page', onPage);
  return problems;
}

export async function signIn(page: Page, server: Server, hash = '#/'): Promise<void> {
  await page.goto(`${server.url}/${hash}`);
  await login(page);
}

export async function login(page: Page, password = PASSWORD): Promise<void> {
  await page.getByLabel('Password', { exact: true }).fill(password);
  await page.getByRole('button', { name: 'Sign in' }).click();
}

/** A second browser with its own session. */
export async function otherBrowser(browser: Browser, server: Server, hash: string): Promise<Page> {
  const context = await browser.newContext({ viewport: { width: 1280, height: 860 }, reducedMotion: 'reduce' });
  const page = await context.newPage();
  await signIn(page, server, hash);
  return page;
}

export const hero = (page: Page): Locator => page.getByTestId('job-hero');

export async function progress(page: Page, model: string): Promise<number> {
  return Number(await page.getByRole('progressbar', { name: `Progress of ${model}`, exact: true }).getAttribute('aria-valuenow'));
}

/** Every file of the model or dataset is on the disk with the same bytes. */
export async function expectSaved(server: Server, model: HubModel, paths = model.files.map((file) => file.path)): Promise<void> {
  for (const file of model.files) {
    const saved = await server.read(`${model.folder}/${file.path}`);
    if (!paths.includes(file.path)) expect(saved, file.path).toBeNull();
    else expect(saved && (saved as Uint8Array & { equals(other: Uint8Array): boolean }).equals(file.data), file.path).toBe(true);
  }
}

/** The finished model is in the library page. */
export async function expectInLibrary(page: Page, model: string): Promise<void> {
  await page.getByRole('link', { name: 'Library', exact: true }).first().click();
  await expect(page.getByTestId('library').getByRole('listitem').filter({ hasText: model })).toBeVisible({ timeout: 60_000 });
}

export async function overflow(page: Page): Promise<number> {
  return page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
}

/** A model with large files, small files and a folder. */
export const addSmall = (hub: Hub, id = 'acme/small-model'): HubModel =>
  hub.add(
    id,
    {
      'config.json': '{"model_type":"tiny"}\n',
      'README.md': '# Small model\n',
      'empty.txt': '',
      'model-00001-of-00002.safetensors': 700_000,
      'model-00002-of-00002.safetensors': 500_000,
      'onnx/model with space.onnx': 300_000,
      'tokenizer.json': '{}',
    },
    { tags: ['safetensors', 'license:apache-2.0'] },
  );
