// Dev-only backend. Choose a scenario with ?scenario=NAME; add &freeze=1 to stop the simulation.
import type { Settings, Storage, StorageTest, WaitReason } from '../lib/api/types';
import { ago, detail, makeJob, models, type MockJob } from './data';

const TB = 1e12;

export function installMock(): void {
  const url = new URLSearchParams(location.search);
  const scenario = url.get('scenario') ?? 'default';
  const frozen = url.get('freeze') === '1';
  const is = (...names: string[]) => names.includes(scenario);

  /* ------------------------------------------------------------ state */

  let signedIn = !is('login', 'login-limited', 'login-down') || sessionStorage.getItem('mock.in') === '1';
  let networkDown = is('login-down', 'server-down');
  let streamDown = is('stream-down');
  const settings: Settings = {
    download_path: is('first-run', 'local-fs') ? null : '/mnt/models',
    parallel_files: 3,
    hf_token_set: !is('gated', 'no-token', 'hf-forbidden'),
    allowed_roots: ['/mnt', '/srv/nfs'],
    version: '0.1.0',
  };
  const initialized = new Set(is('first-run', 'local-fs') ? [] : ['/mnt/models']);

  const storage: Storage = {
    state: 'ok',
    path: '/mnt/models',
    free_bytes: 1.24 * TB,
    total_bytes: 4 * TB,
    reserve_bytes: 5_368_709_120,
    message: null,
  };
  const breakStorage = (state: Storage['state'], message: string | null) => {
    Object.assign(storage, { state, message, free_bytes: null, total_bytes: null });
  };
  if (is('first-run', 'local-fs')) {
    breakStorage('not_configured', null);
    storage.path = null;
  }
  if (is('not-initialized')) breakStorage('not_initialized', 'The marker file .hgds-root is missing.');
  if (is('unavailable', 'waiting-storage')) breakStorage('unavailable', 'stat /mnt/models: Stale file handle (os error 116)');
  if (is('stalled', 'waiting-stalled')) breakStorage('stalled', 'The last check took longer than 10 s.');
  if (is('full')) storage.free_bytes = 16e9;

  const byId = (id: string) => models.find((model) => model.id === id)!;
  const filesOf = (id: string) => detail(byId(id), 'main').files;
  const safe = (id: string) => filesOf(id).filter((file) => !file.path.startsWith('original/'));
  let jobs: MockJob[] = [];

  function library(): MockJob[] {
    const entry = (id: string, minutes: number, files = safe(id)) =>
      makeJob(byId(id), files, {
        progress: 1,
        state: 'done',
        started_at: ago(minutes + 22),
        finished_at: ago(minutes),
        created_at: ago(minutes + 30),
      });
    return [
      entry('cartograph/embed-multilingual-base', 95),
      entry('openvoice/whisper-grande-v3', 1500),
      entry('lumen-labs/lumen-diffusion-xl', 4400),
      entry('fjord/rerank-fjord-m', 9000),
      entry('brightwater/tts-tidal-1', 14_200),
    ];
  }

  const running = (patch: Partial<MockJob> & { progress?: number } = {}) => {
    const job = makeJob(byId('northwind/Aurora-30B-Instruct'), safe('northwind/Aurora-30B-Instruct'), {
      progress: 0.43,
      state: 'running',
      speed_bps: 94_300_000,
      started_at: ago(6),
      created_at: ago(7),
      ...patch,
    });
    let open = 0;
    for (const file of job.files) {
      if (file.state === 'done') continue;
      if (open < settings.parallel_files) {
        file.state = 'downloading';
        // Spread the progress, so three files are partly done at once.
        file.done_bytes = Math.round(file.size * [0.72, 0.41, 0.18][open]!);
        open += 1;
      }
    }
    const last = job.files.findLast((file) => file.state === 'done');
    if (last && job.state === 'running') last.state = 'verifying';
    job.files_done = job.files.filter((file) => file.state === 'done').length;
    job.done_bytes = job.files.reduce((sum, file) => sum + file.done_bytes, 0);
    job.eta_seconds = job.speed_bps ? Math.round((job.total_bytes - job.done_bytes) / job.speed_bps) : null;
    return job;
  };

  function wait(reason: WaitReason): MockJob[] {
    return [running({ wait_reason: reason, speed_bps: 0 }), ...library()];
  }

  if (is('empty', 'first-run', 'local-fs')) jobs = [];
  else if (is('library-only')) jobs = library();
  else if (is('waiting-storage')) jobs = wait('storage_unavailable');
  else if (is('waiting-stalled')) jobs = wait('storage_stalled');
  else if (is('waiting-hf')) jobs = wait('hf_rate_limited');
  else if (is('waiting-network')) jobs = wait('network_retry');
  else if (is('twice')) {
    // The same model twice, and one more with another quantization in the same folder.
    const orion = 'quantfield/Orion-8B-Instruct-GGUF';
    const old = (id: string, files: ReturnType<typeof filesOf>, minutes: number) =>
      makeJob(byId(id), files, { progress: 1, state: 'done', finished_at: ago(minutes), created_at: ago(minutes + 9) });
    const one = filesOf(orion).filter((file) => /Q4_K_M|config/.test(file.path));
    const two = filesOf(orion).filter((file) => /Q8_0\.gguf|config/.test(file.path) && !/mmproj/.test(file.path));
    jobs = [old(orion, two, 10), old(orion, one, 60), old(orion, one, 90), old('fjord/rerank-fjord-m', safe('fjord/rerank-fjord-m'), 200)];
  } else if (is('queue-waits')) {
    jobs = [
      makeJob(byId('tessera/any2any-omni-7b'), safe('tessera/any2any-omni-7b'), { created_at: ago(2) }),
      running({ state: 'queued', wait_reason: 'storage_unavailable', speed_bps: 0 }),
    ];
  } else if (is('complete')) jobs = [running({ progress: 0.96 }), ...library()];
  else {
    const orion = 'quantfield/Orion-8B-Instruct-GGUF';
    jobs = [
      makeJob(byId('tessera/any2any-omni-7b'), safe('tessera/any2any-omni-7b'), { created_at: ago(2) }),
      makeJob(byId('halden/Kestrel-Coder-14B-Instruct-2611-with-a-very-long-model-name-for-layout-tests'), safe('halden/Kestrel-Coder-14B-Instruct-2611-with-a-very-long-model-name-for-layout-tests'), { created_at: ago(4) }),
      running(),
      makeJob(byId(orion), filesOf(orion).filter((file) => /Q4_K_M|mmproj.*f16|json|README/.test(file.path)), { progress: 0.62, state: 'paused', created_at: ago(40), started_at: ago(38) }),
      makeJob(byId('meridian-ai/Solstice-70B'), safe('meridian-ai/Solstice-70B'), {
        progress: 0.08,
        state: 'failed',
        created_at: ago(90),
        started_at: ago(88),
        finished_at: ago(80),
        error: { code: 'hf_forbidden', message: 'Access to model meridian-ai/Solstice-70B is restricted.' },
      }),
      makeJob(byId('opticon/segment-atlas-huge'), safe('opticon/segment-atlas-huge'), { progress: 0.21, state: 'cancelled', created_at: ago(300), finished_at: ago(280) }),
      ...library(),
    ];
    const failed = jobs.find((job) => job.state === 'failed')!;
    const broken = failed.files.find((file) => file.state === 'pending')!;
    broken.state = 'failed';
    broken.error = '403 Forbidden';
    if (is('hash-mismatch')) failed.error = { code: 'hash_mismatch', message: 'model-00001-of-00017.safetensors: sha256 does not match.' };
    if (is('many')) {
      for (const model of models.slice(14)) jobs.push(makeJob(model, filesOf(model.id).slice(0, 4)));
    }
  }

  /* ----------------------------------------------------------- stream */

  const streams = new Set<MockEventSource>();
  let streamSilent = false;
  let opened = 0;

  class MockEventSource extends EventTarget {
    static readonly CONNECTING = 0;
    static readonly OPEN = 1;
    static readonly CLOSED = 2;
    readyState = 0;
    onopen: (() => void) | null = null;
    onerror: (() => void) | null = null;
    onmessage = null;

    constructor(readonly url: string) {
      super();
      opened += 1;
      setTimeout(() => this.#connect(), 30);
    }

    #connect(): void {
      if (this.readyState === 2) return;
      if (is('slow')) return;
      if (networkDown || streamDown || !signedIn) {
        this.readyState = 2;
        this.onerror?.();
        return;
      }
      this.readyState = 1;
      streams.add(this);
      this.onopen?.();
      if (streamSilent) return;
      this.send('snapshot', { jobs: jobs.map(withoutFiles), storage });
    }

    send(name: string, data: unknown): void {
      if (this.readyState !== 1 || streamSilent) return;
      this.dispatchEvent(new MessageEvent(name, { data: JSON.stringify(data) }));
    }

    drop(): void {
      streams.delete(this);
      this.readyState = 2;
      this.onerror?.();
    }

    close(): void {
      this.readyState = 2;
      streams.delete(this);
    }
  }

  const broadcast = (name: string, data: unknown) => streams.forEach((stream) => stream.send(name, data));
  const withoutFiles = ({ files: _, ...job }: MockJob) => job;
  const changed = (job: MockJob) => broadcast('job', job);

  /* ------------------------------------------------------- simulation */

  const STEP = 0.5;
  function tick(): void {
    if (storage.state !== 'ok') return;
    let job = jobs.find((other) => other.state === 'running');
    if (!job) {
      job = jobs.findLast((other) => other.state === 'queued');
      if (!job) return;
      job.state = 'running';
      job.started_at = new Date().toISOString();
    }
    if (job.wait_reason) return;
    const boost = is('complete') ? 12 : 1;
    const speed = (94 + Math.sin(Date.now() / 3100) * 14 + Math.random() * 6) * 1e6 * boost;
    let budget = speed * STEP;
    for (const file of job.files) if (file.state === 'verifying') file.state = 'done';
    for (const file of job.files) {
      if (job.files.filter((other) => other.state === 'downloading').length >= settings.parallel_files) break;
      if (file.state === 'pending') file.state = 'downloading';
    }
    const open = job.files.filter((file) => file.state === 'downloading');
    for (const file of open) {
      const add = Math.min(file.size - file.done_bytes, budget / Math.max(1, open.length));
      file.done_bytes = Math.round(file.done_bytes + add);
      budget -= add / open.length;
      if (file.done_bytes >= file.size) file.state = 'verifying';
    }
    job.speed_bps = Math.round(speed);
    job.done_bytes = job.files.reduce((sum, file) => sum + file.done_bytes, 0);
    job.files_done = job.files.filter((file) => file.state === 'done' || file.state === 'skipped').length;
    job.eta_seconds = Math.round((job.total_bytes - job.done_bytes) / speed);
    if (storage.free_bytes) storage.free_bytes = Math.max(0, storage.free_bytes - speed * STEP);
    if (job.files.every((file) => file.state === 'done')) {
      Object.assign(job, { state: 'done', speed_bps: 0, eta_seconds: null, finished_at: new Date().toISOString() });
    }
    changed(job);
  }
  if (!frozen) setInterval(tick, STEP * 1000);
  setInterval(() => broadcast('ping', {}), 15_000);
  if (is('lost')) {
    setTimeout(() => {
      networkDown = true;
      streams.forEach((stream) => stream.drop());
    }, 600);
  }
  if (is('expired')) setTimeout(() => (signedIn = false), 600);
  if (is('storage-drop')) {
    setTimeout(() => {
      breakStorage('unavailable', 'The marker file .hgds-root is missing.');
      broadcast('storage', storage);
      const job = jobs.find((other) => other.state === 'running');
      if (job) {
        Object.assign(job, { wait_reason: 'storage_unavailable', speed_bps: 0, eta_seconds: null });
        changed(job);
      }
    }, 800);
  }

  /* ---------------------------------------------------------- requests */

  const json = (body: unknown, status = 200, headers: Record<string, string> = {}) =>
    new Response(body === undefined ? null : JSON.stringify(body), {
      status,
      headers: { 'Content-Type': 'application/json', ...headers },
    });
  const fail = (status: number, code: string, message: string, headers?: Record<string, string>) =>
    json({ error: { code, message } }, status, headers);
  const gone = () => json(undefined, 204);

  function testPath(path: string): StorageTest {
    const local = is('local-fs') || path.includes('local');
    const missing = path.includes('missing');
    const readonly = is('not-writable') || path.includes('readonly');
    return {
      path,
      exists: !missing,
      writable: !missing && !readonly,
      initialized: initialized.has(path),
      filesystem: missing ? null : local ? 'ext4' : 'nfs4',
      is_network: !missing && !local,
      free_bytes: missing ? null : local ? 42e9 : 1.24 * TB,
      total_bytes: missing ? null : local ? 240e9 : 4 * TB,
      message: missing
        ? 'No such file or directory (os error 2)'
        : readonly
          ? 'Write test failed: Permission denied (os error 13)'
          : null,
    };
  }

  function pathProblem(path: string): Response | null {
    if (!path.startsWith('/')) return fail(400, 'invalid_path', 'The path must be absolute.');
    if (!settings.allowed_roots.some((root) => path === root || path.startsWith(`${root}/`))) {
      return fail(400, 'path_not_allowed', 'The path is outside the allowed roots.');
    }
    return null;
  }

  const allowed: Record<string, MockJob['state'][]> = {
    pause: ['queued', 'running'],
    resume: ['paused'],
    retry: ['failed'],
    cancel: ['queued', 'running', 'paused', 'failed'],
  };

  function route(method: string, path: string, params: URLSearchParams, body: any): Response {
    if (path === '/login') {
      if (is('login-limited')) return fail(429, 'rate_limited', 'Too many tries.', { 'Retry-After': '42' });
      if (body.password !== 'sunrise') return fail(401, 'invalid_password', 'Wrong password.');
      signedIn = true;
      sessionStorage.setItem('mock.in', '1');
      return gone();
    }
    if (path === '/health') return json({ status: 'ok', version: settings.version });
    if (!signedIn) return fail(401, 'unauthorized', 'Sign in first.');
    if (path === '/logout') {
      signedIn = false;
      sessionStorage.removeItem('mock.in');
      return gone();
    }

    if (path === '/models') {
      if (is('hf-down')) return fail(502, 'hf_unavailable', 'error sending request for url (huggingface.co)');
      if (is('hf-limited')) return fail(503, 'hf_rate_limited', 'Too many requests.', { 'Retry-After': '30' });
      const q = (params.get('q') ?? '').toLowerCase();
      const task = params.get('task');
      const tag = params.get('library');
      const sort = params.get('sort') ?? 'trending';
      let found = models.filter(
        (model) =>
          model.id.toLowerCase().includes(q) &&
          (!task || model.pipeline_tag === task) &&
          (!tag || model.library_name === tag || model.tags.includes(tag)),
      );
      if (is('search-empty')) found = [];
      if (sort === 'downloads') found = [...found].sort((a, b) => b.downloads - a.downloads);
      if (sort === 'likes') found = [...found].sort((a, b) => b.likes - a.likes);
      if (sort === 'modified') found = [...found].sort((a, b) => b.last_modified!.localeCompare(a.last_modified!));
      const start = Number(params.get('cursor') ?? 0);
      if (is('more-fails') && start > 0) return fail(502, 'hf_unavailable', 'timeout');
      const next = start + 20 < found.length ? String(start + 20) : null;
      return json({ items: found.slice(start, start + 20), next_cursor: next });
    }
    if (path === '/model') {
      if (is('hf-down')) return fail(502, 'hf_unavailable', 'timeout');
      if (is('hf-forbidden')) return fail(403, 'hf_forbidden', 'Access is restricted.');
      const revision = params.get('revision') ?? 'main';
      const model = models.find((other) => other.id === params.get('id'));
      if (!model || revision === 'nope') return fail(404, 'hf_not_found', 'Repository or revision not found.');
      const found = detail(model, revision);
      if (is('no-files')) Object.assign(found, { files: [], total_size: 0 });
      const helper = (path: string) => ({ path, size: 4e8, lfs: true });
      if (is('helpers')) found.files = [...found.files, helper('mtp-Orion-8B-Q4_K_M.gguf'), helper('Orion-8B-LoRA.gguf')];
      if (is('helpers-only')) found.files = [helper('mtp-Orion-8B-Q4_K_M.gguf'), helper('Orion-8B-LoRA.gguf')];
      if (is('many-files')) {
        found.files = Array.from({ length: 900 }, (_, i) => ({
          path: `data/part-${String(i % 30).padStart(2, '0')}/chunk-${String(i).padStart(4, '0')}.safetensors`,
          size: 4e7 + i * 1000,
          lfs: true,
        }));
      }
      return json(found);
    }

    if (path === '/jobs' && method === 'GET') return json({ jobs: jobs.map(withoutFiles) });
    if (path === '/jobs' && method === 'POST') {
      if (!settings.download_path) return fail(409, 'not_initialized', 'No download path.');
      if (is('no-space')) return fail(507, 'insufficient_space', 'Not enough free space.');
      const model = byId(body.model_id);
      const open = jobs.some((job) => job.model_id === model.id && ['queued', 'running', 'paused', 'failed'].includes(job.state));
      if (open) return fail(409, 'duplicate_job', 'An unfinished job exists.');
      const all = detail(model, body.revision).files;
      const wanted = body.files ? all.filter((file) => body.files.includes(file.path)) : all;
      const job = makeJob(model, wanted, { revision: body.revision, commit: body.commit ?? detail(model, body.revision).commit, created_at: new Date().toISOString() });
      jobs.unshift(job);
      changed(job);
      return json(job, 201);
    }
    const match = /^\/jobs\/([^/]+)(?:\/(\w+))?$/.exec(path);
    if (match) {
      const job = jobs.find((other) => other.id === match[1]);
      if (!job) return fail(404, 'not_found', 'No such job.');
      if (method === 'GET') {
        return is('files-fail') ? fail(500, 'internal', 'database is locked') : json(job);
      }
      if (method === 'DELETE') {
        jobs = jobs.filter((other) => other !== job);
        broadcast('job_removed', { id: job.id });
        return gone();
      }
      const action = match[2] ?? '';
      if (!allowed[action]?.includes(job.state) || is('race')) {
        return fail(409, 'invalid_state', 'Not possible in this state.');
      }
      job.state = ({ pause: 'paused', resume: 'queued', retry: 'queued', cancel: 'cancelled' } as const)[action as 'pause']!;
      Object.assign(job, { speed_bps: 0, eta_seconds: null, wait_reason: null, error: null });
      for (const file of job.files) {
        if (file.state !== 'done' && file.state !== 'skipped') Object.assign(file, { state: 'pending', error: null });
      }
      changed(job);
      return json(withoutFiles(job));
    }

    if (path === '/settings' && method === 'GET') {
      return is('settings-fail') ? fail(500, 'internal', 'database is locked') : json(settings);
    }
    if (path === '/settings' && method === 'PUT') {
      if (body.parallel_files) settings.parallel_files = body.parallel_files;
      if (body.download_path) {
        const problem = pathProblem(body.download_path);
        if (problem) return problem;
        if (!initialized.has(body.download_path)) return fail(409, 'not_initialized', 'The folder has no marker.');
        settings.download_path = body.download_path;
        Object.assign(storage, { state: 'ok', path: body.download_path, free_bytes: 1.24 * TB, total_bytes: 4 * TB, message: null });
        broadcast('storage', storage);
      }
      return json(settings);
    }
    if (path === '/storage' && method === 'GET') return json(storage);
    if (path === '/storage/test') return pathProblem(body.path) ?? json(testPath(body.path));
    if (path === '/storage/initialize') {
      const problem = pathProblem(body.path);
      if (problem) return problem;
      initialized.add(body.path);
      if (body.path === storage.path) {
        Object.assign(storage, { state: 'ok', free_bytes: 1.24 * TB, total_bytes: 4 * TB, message: null });
        broadcast('storage', storage);
      }
      return json(testPath(body.path));
    }
    return fail(404, 'not_found', 'No such route.');
  }

  const realFetch = window.fetch.bind(window);
  const hanging = new Set<string>();
  /** Answers that are ready but still on their way. */
  const held = new Map<string, (() => void)[]>();
  const SLOW = new Set(['/models', '/model', '/jobs', '/storage', '/settings']);
  window.fetch = async (input, init) => {
    const target = new URL(input instanceof Request ? input.url : String(input), location.href);
    if (!target.pathname.startsWith('/api/')) return realFetch(input, init);
    const path = target.pathname.slice(4);
    const stuck = hanging.has(path) || is('slow') && SLOW.has(path) && path !== '/settings';
    await new Promise<void>((resolve, reject) => {
      const timer = stuck ? undefined : setTimeout(resolve, 60 + Math.random() * 90);
      init?.signal?.addEventListener('abort', () => {
        clearTimeout(timer);
        reject(new DOMException('Aborted', 'AbortError'));
      });
    });
    if (networkDown) throw new TypeError('Failed to fetch');
    (window as never as { __mock: { requests: unknown[] } }).__mock.requests.push({
      method: init?.method ?? 'GET',
      path,
      body: init?.body ? JSON.parse(String(init.body)) : null,
    });
    const answer = route(init?.method ?? 'GET', path, target.searchParams, init?.body ? JSON.parse(String(init.body)) : {});
    const waiting = held.get(`${init?.method ?? 'GET'} ${path}`);
    if (waiting) await new Promise<void>((resolve) => waiting.push(resolve));
    return answer;
  };
  window.EventSource = MockEventSource as unknown as typeof EventSource;

  // For tests: change the world from the outside.
  Object.assign(window, {
    __mock: {
      restore() {
        networkDown = false;
        streamDown = false;
      },
      drop() {
        networkDown = true;
        streams.forEach((stream) => stream.drop());
      },
      /** A frozen server: the connection stays open, but nothing comes. */
      silence(on: boolean) {
        streamSilent = on;
      },
      /** Changes a job. Without `tell` nobody hears about it, as if no stream were open. */
      change(id: string, patch: Partial<MockJob>, tell = false) {
        const job = jobs.find((other) => other.model_id === id)!;
        Object.assign(job, patch);
        if (tell) changed(job);
      },
      /** Requests to this path get no answer. */
      hang(path: string) {
        hanging.add(path);
      },
      /** Answers to this request ('GET /settings') are made now but arrive at `release`. */
      hold(request: string) {
        held.set(request, []);
      },
      release(request: string) {
        held.get(request)?.forEach((arrive) => arrive());
        held.delete(request);
      },
      /** How many answers are held back. */
      held: (request: string) => held.get(request)?.length ?? 0,
      streams: () => ({ open: streams.size, opened }),
      requests: [] as { method: string; path: string; body: unknown }[],
    },
  });
}
