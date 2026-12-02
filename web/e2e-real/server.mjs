// Starts and stops a real hgds-server with its own folders.
import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { access, mkdir, mkdtemp, readdir, readFile, rename, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

export const PASSWORD = 'correct horse';
export const BINARY = process.env.HGDS_SERVER_BIN ?? fileURLToPath(new URL('../../target/release/hgds-server', import.meta.url));
const DIST = fileURLToPath(new URL('../dist/index.html', import.meta.url));

export function checkBinary() {
  if (!existsSync(BINARY)) {
    throw new Error(`No server binary at ${BINARY}.\nBuild it: pnpm build, then scripts/cargo-capped.sh build --release -p hgds-server. Or set HGDS_SERVER_BIN.`);
  }
}

/**
 * @param {{ port: number, hubBase?: string, token?: string, roots?: string[], home?: string }} options
 */
export async function makeServer({ port, hubBase, token, roots, home }) {
  checkBinary();
  const dir = home ?? (await mkdtemp(join(tmpdir(), 'hgds-real-')));
  const data = join(dir, 'data');
  const share = join(dir, 'share');
  const models = join(share, 'models');
  await mkdir(models, { recursive: true });

  let child = null;
  let exited = Promise.resolve();
  let log = '';

  const server = {
    url: `http://127.0.0.1:${port}`,
    dir,
    /** The only allowed root. */
    share,
    /** A folder below it, for the downloads. */
    models,
    log: () => log,
    pid: () => child?.pid ?? null,

    async start() {
      if (child) throw new Error('The server runs already.');
      // A clean environment: no token of the developer may reach the server.
      const mine = spawn(BINARY, [], {
        cwd: dir,
        env: {
          PATH: process.env.PATH,
          HOME: dir,
          HGDS_BIND: `127.0.0.1:${port}`,
          HGDS_PASSWORD: PASSWORD,
          HGDS_DATA_DIR: data,
          HGDS_ALLOWED_ROOTS: (roots ?? [share]).join(':'),
          ...(hubBase ? { HGDS_HF_BASE: hubBase } : {}),
          ...(token ? { HF_TOKEN: token } : {}),
        },
        stdio: ['ignore', 'pipe', 'pipe'],
      });
      child = mine;
      mine.stdout.on('data', (text) => (log += text));
      mine.stderr.on('data', (text) => (log += text));
      exited = new Promise((resolve) => mine.once('exit', () => resolve(undefined)));
      // A busy disk can make the first start slow.
      for (let i = 0; i < 300; i += 1) {
        if (mine.exitCode !== null) break;
        const ok = await fetch(`${server.url}/api/health`).then((answer) => answer.ok, () => false);
        if (ok && mine.exitCode === null) return;
        await new Promise((next) => setTimeout(next, 100));
      }
      await server.stop();
      throw new Error(`The server did not start:\n${log}`);
    },

    /** Stops the server like systemd does. Returns the milliseconds it took. */
    async stop() {
      const mine = child;
      if (!mine) return 0;
      child = null;
      const begin = Date.now();
      if (mine.exitCode === null) mine.kill('SIGTERM');
      const force = setTimeout(() => mine.kill('SIGKILL'), 15_000);
      await exited;
      clearTimeout(force);
      return Date.now() - begin;
    },

    /** The process stands still: connections stay open, but nothing answers. */
    freeze: () => child?.kill('SIGSTOP'),
    thaw: () => child?.kill('SIGCONT'),

    async cleanUp() {
      server.thaw();
      await server.stop();
      // `dir` comes from mkdtemp above.
      if (!home && dir.includes('hgds-real-')) await rm(dir, { recursive: true, force: true });
    },

    /** The bytes of a file below the models folder, or null. */
    read: (path) => readFile(join(models, path)).catch(() => null),
    list: (path) => readdir(join(models, path)).catch(() => []),
    exists: (path) => access(join(models, path)).then(() => true, () => false),
    makeFolder: (path) => mkdir(join(share, path), { recursive: true }),
    hideMarker: () => rename(join(models, '.hgds-root'), join(share, 'hidden-marker')),
    restoreMarker: () => rename(join(share, 'hidden-marker'), join(models, '.hgds-root')),
    write: (path, text) => writeFile(join(models, path), text),
  };
  return server;
}

/** A binary that was built before the last `pnpm build` would test an old interface. */
export async function checkInterface(url) {
  const served = await fetch(url).then((answer) => answer.text());
  const built = await readFile(DIST, 'utf8').catch(() => '');
  if (served !== built) throw new Error(`${BINARY} does not hold the current web/dist. Run pnpm build and build the server again.`);
}

/** Signs in and prepares the models folder through the API. Returns a small client. */
export async function apiClient(server) {
  const login = await fetch(`${server.url}/api/login`, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ password: PASSWORD }),
  });
  const cookie = login.headers.get('set-cookie')?.split(';')[0] ?? '';
  return async (method, path, body) => {
    const answer = await fetch(`${server.url}/api${path}`, {
      method,
      headers: { Cookie: cookie, ...(method === 'GET' ? {} : { 'Content-Type': 'application/json' }) },
      body: method === 'GET' ? undefined : JSON.stringify(body ?? {}),
    });
    const text = await answer.text();
    if (!answer.ok) throw new Error(`${method} ${path}: ${answer.status} ${text}`);
    return text ? JSON.parse(text) : null;
  };
}

export async function setUp(server) {
  const call = await apiClient(server);
  await call('POST', '/storage/initialize', { path: server.models });
  await call('PUT', '/settings', { download_path: server.models });
  return call;
}
