// Dev-only backend. Choose a scenario with ?scenario=NAME; add &freeze=1 to stop the simulation.
import type { Access, AccessProfile, RepoKind, Settings, Storage, StorageTest, WaitReason } from '../lib/api/types';
import { formFor } from './access';
import { ago, authors, datasets, detail, makeJob, MANY_FILES, models, parquetPreview, type MockJob } from './data';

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
    hf_token_source: is('gated', 'no-token', 'hf-forbidden') ? null : is('env-token') ? 'env' : 'ui',
    hf_user: is('gated', 'no-token', 'hf-forbidden', 'env-token') ? null : 'ada-l',
    allowed_roots: ['/mnt', '/srv/nfs'],
    version: '0.1.0',
    datasets_path: is('datasets-folder', 'datasets-move-fail') ? '/srv/nfs/datasets' : null,
    datasets_elsewhere: 0,
  };
  if (is('old-server')) {
    delete settings.hf_token_source;
    delete settings.hf_user;
    delete settings.datasets_path;
    delete settings.datasets_elsewhere;
  }
  const empty = is('profile-empty', 'access-nothing');
  let profile: AccessProfile = {
    first_name: empty ? '' : 'Ada',
    last_name: empty ? '' : 'Lovelace',
    email: empty ? '' : 'ada@example.org',
    date_of_birth: '',
    country: empty ? '' : 'ES',
    affiliation: empty ? '' : 'Analytical Engines',
    job_title: '',
    website: '',
    intended_use: empty ? '' : 'Research on my own server, not for sale.',
    accept_terms: is('access-ready', 'access-terms'),
    custom: empty ? [] : [{ label: 'Phone', value: '+34 600 000 000' }],
  };
  /** What the Hub knows: the state of each model that was asked for. */
  const asked = new Map<string, Access['status']>();
  let formFails = is('access-changed');
  let formVersion = 1;
  let accessFails = is('access-fail');
  /** The error of the next delete with files, refresh of the free space or link. */
  let failing = { delete: is('delete-fail'), refresh: is('refresh-fail'), link: is('link-fail') };
  /** Bytes of deleted files that the file server does not show yet. */
  let freed = 0;

  const listOf = (kind: RepoKind) => (kind === 'dataset' ? datasets : models);
  const keyOf = (kind: RepoKind, id: string) => (kind === 'dataset' ? `datasets/${id}` : id);

  function access(kind: RepoKind, id: string): Access {
    const model = listOf(kind).find((other) => other.id === id);
    const gated = !model?.gated ? null : model.id.startsWith('meridian') ? 'manual' : 'auto';
    const wanted = /^access-(open|granted|none|pending|rejected|unknown)$/.exec(scenario)?.[1] as Access['status'] | undefined;
    return {
      kind,
      id,
      gated,
      status: !gated ? 'open' : !settings.hf_token_set ? 'no_token' : (asked.get(keyOf(kind, id)) ?? wanted ?? 'none'),
      ...formFor(scenario, profile, formVersion),
      page_url: `https://huggingface.co/${keyOf(kind, id)}`,
    };
  }

  const initialized = new Set(is('first-run', 'local-fs') ? [] : ['/mnt/models']);
  if (is('datasets-folder', 'datasets-move-fail')) initialized.add('/srv/nfs/datasets');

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
  if (is('unavailable', 'waiting-storage', 'preview-offline')) breakStorage('unavailable', 'stat /mnt/models: Stale file handle (os error 116)');
  if (is('stalled', 'waiting-stalled')) breakStorage('stalled', 'The last check took longer than 10 s.');
  if (is('full')) storage.free_bytes = 16e9;

  const byId = (id: string, kind: RepoKind = 'model') => listOf(kind).find((model) => model.id === id)!;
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
    if (last && job.state === 'running') {
      last.state = 'verifying';
      // A resumed file is read once more at the end, for its check.
      if (is('checking')) last.checked_bytes = Math.round(last.size * 0.375);
    }
    job.files_done = job.files.filter((file) => file.state === 'done').length;
    job.done_bytes = job.files.reduce((sum, file) => sum + file.done_bytes, 0);
    job.eta_seconds = job.speed_bps ? Math.round((job.total_bytes - job.done_bytes) / job.speed_bps) : null;
    return job;
  };

  function wait(reason: WaitReason): MockJob[] {
    return [running({ wait_reason: reason, speed_bps: 0 }), ...library()];
  }

  if (is('empty', 'first-run', 'local-fs')) jobs = [];
  else if (is('preview', 'preview-offline')) {
    // Done datasets for the data preview: shards, thousands of files, no Parquet, and one broken file.
    const done = (id: string, minutes: number, extra: { path: string; size: number; lfs: boolean }[] = []) =>
      makeJob(byId(id, 'dataset'), [...detail(byId(id, 'dataset'), 'main').files, ...extra], {
        state: 'done',
        progress: 1,
        created_at: ago(minutes + 10),
        finished_at: ago(minutes),
      });
    jobs = [
      done('northwind/instruct-mix-2', 20, [
        { path: 'raw/legacy-export.parquet', size: 9_400_000, lfs: true },
        { path: 'raw/huge-export.parquet', size: 41_000_000_000, lfs: true },
        { path: 'wide/features.parquet', size: 88_000_000, lfs: true },
      ]),
      done(MANY_FILES, 60),
      done('quiz-mini', 90),
      ...library(),
    ];
  }
  else if (is('library-only')) jobs = library();
  else if (is('one-file')) {
    const orion = 'quantfield/Orion-8B-Instruct-GGUF';
    jobs = [makeJob(byId(orion), filesOf(orion).filter((file) => /Q4_K_M\.gguf/.test(file.path)), { progress: 1, state: 'done', finished_at: ago(10), created_at: ago(19) }), ...library()];
  }
  else if (is('datasets', 'datasets-folder', 'datasets-move-fail')) {
    const ds = (id: string, patch: Partial<MockJob> & { progress?: number }) => makeJob(byId(id, 'dataset'), detail(byId(id, 'dataset'), 'main').files, patch);
    const ticks = ds(MANY_FILES, { state: 'running', progress: 0.4, speed_bps: 94_300_000, created_at: ago(4), started_at: ago(3) });
    for (const file of ticks.files.filter((other) => other.state === 'pending').slice(0, 3)) file.state = 'downloading';
    jobs = [
      ds('opticon/street-objects', { created_at: ago(2) }),
      ticks,
      ds('meridian-ai/solstice-prompts', { state: 'failed', progress: 0.1, created_at: ago(30), error: { code: 'hf_forbidden', message: 'Access to dataset meridian-ai/solstice-prompts is restricted.' } }),
      ds('northwind/instruct-mix-2', { state: 'done', progress: 1, created_at: ago(80), finished_at: ago(70) }),
      ds('quiz-mini', { state: 'done', progress: 1, created_at: ago(90), finished_at: ago(88) }),
      ...library(),
    ];
  } else if (is('same-id')) {
    const id = 'northwind/Aurora-30B-Instruct';
    jobs = [running(), makeJob(byId(id, 'dataset'), detail(byId(id, 'dataset'), 'main').files, { state: 'done', progress: 1, created_at: ago(50), finished_at: ago(40) })];
  } else if (is('waiting-storage')) jobs = wait('storage_unavailable');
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
  /** Jobs of an old server have no kind. */
  const wire = <T extends object>(job: T): T => (is('old-jobs') ? { ...job, kind: undefined } : job);
  const withoutFiles = ({ files: _, ...job }: MockJob) => wire(job);
  const changed = (job: MockJob) => broadcast('job', wire(job));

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
    let free = settings.parallel_files - job.files.filter((other) => other.state === 'downloading').length;
    for (const file of job.files) {
      if (free <= 0) break;
      if (file.state !== 'pending') continue;
      file.state = 'downloading';
      free -= 1;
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

  /** One folder is the other, or inside it. */
  const overlaps = (a: string, b: string) => a === b || a.startsWith(`${b}/`) || b.startsWith(`${a}/`);
  const inside = (path: string, folder: string) => path.startsWith(`${folder}/`);
  const unfinished = (job: MockJob) => ['queued', 'running', 'paused', 'failed'].includes(job.state);

  /** The folders of datasets that are not in the dataset folder, with their jobs. */
  function datasetsElsewhere(): MockJob[][] {
    const target = settings.datasets_path;
    if (!target) return [];
    const folders = new Map<string, MockJob[]>();
    for (const job of jobs) {
      if (job.kind !== 'dataset' || inside(job.destination, target)) continue;
      const key = `${job.root}\n${job.destination}`;
      folders.set(key, [...(folders.get(key) ?? []), job]);
    }
    return [...folders.values()];
  }
  const targetOf = (group: MockJob[]) => `${settings.datasets_path}/${group[0]!.model_id}`;
  /**
   * Folders of done and cancelled jobs move. Unfinished downloads stay where they are, and so
   * does a folder whose new place an unfinished job uses. A missing folder only gets the new place.
   */
  const movable = (group: MockJob[]) =>
    !group.some(unfinished) && !jobs.some((job) => unfinished(job) && job.destination === targetOf(group));

  /** The settings as the server tells them now. */
  function view(): Settings {
    if ('datasets_path' in settings) settings.datasets_elsewhere = datasetsElsewhere().filter(movable).length;
    return settings;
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

    const kind = (params.get('kind') ?? body.kind ?? 'model') as RepoKind;
    if (path === '/models') {
      if (is('hf-down')) return fail(502, 'hf_unavailable', 'error sending request for url (huggingface.co)');
      if (is('hf-limited')) return fail(503, 'hf_rate_limited', 'Too many requests.', { 'Retry-After': '30' });
      const q = (params.get('q') ?? '').toLowerCase();
      const task = params.get('task');
      const tag = params.get('library');
      const sort = params.get('sort') ?? 'trending';
      const author = params.get('author');
      let found = listOf(kind).filter(
        (model) =>
          (!author || model.id.startsWith(`${author}/`)) &&
          model.id.toLowerCase().includes(q) &&
          (!task || model.pipeline_tag === task || (kind === 'dataset' && model.tags.includes(`task_categories:${task}`))) &&
          (!tag || (kind === 'dataset' ? model.tags.includes(`format:${tag}`) : model.library_name === tag || model.tags.includes(tag))),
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
    if (path === '/author') {
      // An older server has no such route.
      if (is('old-server')) return fail(404, 'not_found', 'No such route.');
      if (is('hf-down')) return fail(502, 'hf_unavailable', 'timeout');
      const asked = params.get('name') ?? '';
      if (!/^\w(?:[\w.-]*[\w-])?$/.test(asked)) return fail(400, 'invalid_request', 'The name is not valid.');
      // Like the Hub: the profile is found in any case and comes back with the right case.
      const owners = [...Object.keys(authors), ...[...models, ...datasets].map((repo) => repo.id.split('/')[0]!)];
      const name = owners.find((owner) => owner.toLowerCase() === asked.toLowerCase()) ?? asked;
      const owns = (list: typeof models) => list.filter((model) => model.id.startsWith(`${name}/`)).length;
      const [ownModels, ownDatasets] = [owns(models), owns(datasets)];
      const known = authors[name];
      if (!known && !ownModels && !ownDatasets) return fail(404, 'hf_not_found', 'User or organization not found.');
      return json({
        name,
        fullname: known ? known.fullname : name,
        kind: known?.kind ?? 'org',
        num_models: ownModels,
        num_datasets: ownDatasets,
        num_followers: known ? known.num_followers : null,
        verified: known?.verified ?? false,
        pro: known?.pro ?? false,
      });
    }
    if (path === '/model') {
      if (is('hf-down')) return fail(502, 'hf_unavailable', 'timeout');
      if (is('hf-forbidden')) return fail(403, 'hf_forbidden', 'Access is restricted.');
      const revision = params.get('revision') ?? 'main';
      const model = listOf(kind).find((other) => other.id === params.get('id'));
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
      const model = byId(body.model_id, kind);
      const open = jobs.some((job) => job.kind === kind && job.model_id === model.id && ['queued', 'running', 'paused', 'failed'].includes(job.state));
      if (open) return fail(409, 'duplicate_job', 'An unfinished job exists.');
      const all = detail(model, body.revision).files;
      const wanted = body.files ? all.filter((file) => body.files.includes(file.path)) : all;
      const job = makeJob(model, wanted, { revision: body.revision, commit: body.commit ?? detail(model, body.revision).commit, created_at: new Date().toISOString() });
      if (kind === 'dataset' && settings.datasets_path) Object.assign(job, { root: settings.datasets_path, destination: `${settings.datasets_path}/${model.id}` });
      jobs.unshift(job);
      changed(job);
      return json(wire(job), 201);
    }
    const preview = /^\/jobs\/([^/]+)\/preview$/.exec(path);
    if (preview && method === 'GET') {
      const job = jobs.find((other) => other.id === preview[1]);
      if (!job) return fail(404, 'not_found', 'No such job.');
      if (storage.state !== 'ok') return fail(503, 'storage_unavailable', storage.message ?? 'The download folder is not reachable.');
      const offset = Number(params.get('offset') ?? 0);
      const limit = Number(params.get('limit') ?? 50);
      if (!Number.isInteger(offset) || offset < 0 || !Number.isInteger(limit) || limit < 1 || limit > 200) {
        return fail(400, 'invalid_request', 'offset must be 0 or more and limit from 1 to 200.');
      }
      const file = job.files.find((other) => other.path === params.get('path'));
      if (!file || (file.state !== 'done' && file.state !== 'skipped')) return fail(404, 'not_found', 'No such file in this job.');
      if (/huge/.test(file.path)) return fail(422, 'unreadable_file', 'the file needs too much memory or time to read');
      const page = parquetPreview(job.model_id, file.path, file.size, offset, limit);
      if (!page) return fail(422, 'unreadable_file', `${file.path}: Parquet magic bytes not found in footer. Either the file is corrupted or this is not a parquet file.`);
      return json(page);
    }
    const match = /^\/jobs\/([^/]+)(?:\/(\w+))?$/.exec(path);
    if (match) {
      const job = jobs.find((other) => other.id === match[1]);
      if (!job) return fail(404, 'not_found', 'No such job.');
      if (method === 'GET') {
        return is('files-fail') ? fail(500, 'internal', 'database is locked') : json(job);
      }
      if (method === 'DELETE' && params.get('files') === 'true') {
        if (job.state !== 'done') return fail(409, 'invalid_state', 'Only a finished download has files to delete.');
        if (failing.delete || storage.state !== 'ok') return fail(503, 'storage_unavailable', storage.message ?? 'Cannot delete the files: Permission denied (os error 13)');
        const others = jobs.filter((other) => other !== job && other.destination === job.destination);
        const kept = job.files.filter((file) => others.some((other) => other.files.some((item) => item.path === file.path)));
        const gone = job.files.filter((file) => !kept.includes(file));
        const bytes = gone.reduce((sum, file) => sum + file.size, 0);
        freed += bytes;
        jobs = jobs.filter((other) => other !== job);
        broadcast('job_removed', { id: job.id });
        return json({ removed_files: gone.length, kept_files: kept.length, freed_bytes: bytes });
      }
      if (method === 'DELETE') {
        jobs = jobs.filter((other) => other !== job);
        broadcast('job_removed', { id: job.id });
        return gone();
      }
      const action = match[2] ?? '';
      if (action === 'link') {
        if (job.state !== 'done') return fail(409, 'invalid_state', 'The download is not finished.');
        if (storage.state !== 'ok') return fail(503, 'storage_unavailable', storage.message ?? 'The download folder is not reachable.');
        if (is('link-denied')) return fail(503, 'storage_unavailable', 'Cannot read config.json: Permission denied (os error 13)');
        if (failing.link) return fail(404, 'not_found', 'model-00002-of-00004.safetensors is missing.');
        const archive = job.files.length !== 1;
        const base = archive ? `${job.model_id.replace('/', '--')}.tar` : job.files[0]!.path.split('/').at(-1)!;
        const name = is('odd-name') ? `it's odd.tar` : base;
        const token = Array.from({ length: 64 }, (_, i) => ((i * 7 + job.id.length * 5 + i * i) % 16).toString(16)).join('');
        return json({
          path: `/api/download/${token}/${encodeURIComponent(name)}`,
          name,
          // A tar has a header of 512 bytes for each file, and fills the last block.
          size: archive ? job.files.reduce((sum, file) => sum + 512 + Math.ceil(file.size / 512) * 512, 1024) : job.total_bytes,
          archive,
          expires_at: new Date(Date.now() + 86_400_000).toISOString(),
        });
      }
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
      return is('settings-fail') ? fail(500, 'internal', 'database is locked') : json(view());
    }
    if (path === '/settings' && method === 'PUT') {
      if (body.parallel_files) settings.parallel_files = body.parallel_files;
      if (body.download_path) {
        const problem = pathProblem(body.download_path);
        if (problem) return problem;
        if (settings.datasets_path && overlaps(body.download_path, settings.datasets_path)) {
          return fail(400, 'invalid_request', 'The download folder and the dataset folder must not be the same or inside each other.');
        }
        if (!initialized.has(body.download_path)) return fail(409, 'not_initialized', 'The folder has no marker.');
        settings.download_path = body.download_path;
        Object.assign(storage, { state: 'ok', path: body.download_path, free_bytes: 1.24 * TB, total_bytes: 4 * TB, message: null });
        broadcast('storage', storage);
      }
      if (body.datasets_path === '') settings.datasets_path = null;
      else if (typeof body.datasets_path === 'string') {
        const problem = pathProblem(body.datasets_path);
        if (problem) return problem;
        if (settings.download_path && overlaps(body.datasets_path, settings.download_path)) {
          return fail(400, 'invalid_request', 'The dataset folder and the download folder must not be the same or inside each other.');
        }
        if (!initialized.has(body.datasets_path)) return fail(409, 'not_initialized', 'The folder has no marker.');
        settings.datasets_path = body.datasets_path;
      }
      return json(view());
    }
    if (path === '/token' && method === 'PUT') {
      const token = String(body.token ?? '');
      if (is('hf-down')) return fail(502, 'hf_unavailable', 'error sending request for url (huggingface.co)');
      if (!/^hf_\w{4,}$/.test(token) || token.includes('bad')) return fail(400, 'invalid_token', 'The Hub answered 401.');
      Object.assign(settings, { hf_token_set: true, hf_token_source: 'ui', hf_user: 'grace-h' });
      return json(view());
    }
    if (path === '/token' && method === 'DELETE') {
      if (is('token-remove-fail')) return fail(500, 'internal', 'Read-only file system (os error 30)');
      const env = is('both-tokens');
      Object.assign(settings, { hf_token_set: env, hf_token_source: env ? 'env' : null, hf_user: null });
      return json(view());
    }
    if (path === '/access-profile' && method === 'GET') {
      return is('profile-fail') ? fail(500, 'internal', 'database is locked') : json(profile);
    }
    if (path === '/access-profile' && method === 'PUT') {
      if (is('profile-refused')) return fail(400, 'invalid_request', 'The field email is not valid.');
      profile = body;
      return json(profile);
    }
    if (path === '/access' && method === 'GET') {
      if (accessFails || networkDown) return fail(502, 'hf_unavailable', 'timeout');
      return json(access(kind, params.get('id') ?? ''));
    }
    if (path === '/access' && method === 'POST') {
      const form = access(kind, body.id);
      if (is('access-refused')) return fail(403, 'hf_forbidden', 'This token cannot ask for access.');
      if (formFails) {
        formFails = false;
        return fail(400, 'invalid_request', 'The answers do not fit the form.');
      }
      if (typeof body.form_id !== 'string') return fail(400, 'invalid_request', 'form_id is missing.');
      if (body.form_id !== form.form_id) return fail(409, 'form_changed', 'The authors changed the form.');
      const names = form.fields.map((field) => field.name);
      const good = names.length === Object.keys(body.answers).length && names.every((name) => body.answers[name] === true || (typeof body.answers[name] === 'string' && body.answers[name].trim()));
      if (!good) return fail(400, 'invalid_request', 'Answer all fields.');
      const listed = form.fields.every((field) => field.type !== 'select' || field.options.some((option) => option.value === body.answers[field.name]));
      if (!listed) return fail(400, 'invalid_request', 'That is not an option.');
      asked.set(keyOf(kind, body.id), form.gated === 'auto' ? 'granted' : 'pending');
      if (is('access-lost')) throw new TypeError('Failed to fetch');
      return json(access(kind, body.id));
    }
    if (path === '/storage' && method === 'GET') return json(storage);
    if (path === '/storage/refresh' && method === 'POST') {
      if (failing.refresh) return fail(500, 'internal', 'The check did not end in time.');
      if (freed && storage.free_bytes != null) {
        storage.free_bytes += freed;
        freed = 0;
        broadcast('storage', storage);
      }
      return json(storage);
    }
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
    if (path === '/storage/move-datasets' && method === 'POST') {
      const target = settings.datasets_path;
      if (!target) return fail(409, 'not_initialized', 'No dataset folder is set.');
      const result = { moved: 0, skipped: 0, failed: [] as { model_id: string; message: string }[] };
      for (const group of datasetsElsewhere()) {
        const id = group[0]!.model_id;
        if (!movable(group)) result.skipped += 1;
        else if (is('datasets-move-fail') && id === 'quiz-mini') {
          result.failed.push({ model_id: id, message: `rename ${group[0]!.destination}: Directory not empty (os error 39)` });
        } else {
          for (const job of group) {
            Object.assign(job, { root: target, destination: targetOf(group) });
            changed(job);
          }
          result.moved += 1;
        }
      }
      return json(result);
    }
    return fail(404, 'not_found', 'No such route.');
  }

  const realFetch = window.fetch.bind(window);
  const hanging = new Set<string>();
  /** Answers that are ready but still on their way. */
  const held = new Map<string, (() => void)[]>();
  const lost = new Set<string>();
  /** Requests that the server works on until `finish`. */
  const working = new Map<string, (() => void)[]>();
  const SLOW = new Set(['/models', '/model', '/author', '/jobs', '/storage', '/settings', '/access', '/access-profile']);
  window.fetch = async (input, init) => {
    const target = new URL(input instanceof Request ? input.url : String(input), location.href);
    if (!target.pathname.startsWith('/api/')) return realFetch(input, init);
    const path = target.pathname.slice(4);
    const stuck = hanging.has(path) || is('slow') && SLOW.has(path) && path !== '/settings';
    await new Promise<void>((resolve, reject) => {
      // Reading a Parquet file on the share takes a little longer.
      const late = path.endsWith('/preview') ? 150 + Math.random() * 200 : 0;
      const timer = stuck ? undefined : setTimeout(resolve, 60 + Math.random() * 90 + late);
      init?.signal?.addEventListener('abort', () => {
        clearTimeout(timer);
        reject(new DOMException('Aborted', 'AbortError'));
      });
    });
    if (networkDown) throw new TypeError('Failed to fetch');
    (window as never as { __mock: { requests: unknown[] } }).__mock.requests.push({
      method: init?.method ?? 'GET',
      path,
      // Only when there is one, so the requests without one look the same as before.
      ...(target.search ? { query: target.search } : {}),
      body: init?.body ? JSON.parse(String(init.body)) : null,
    });
    const run = () => route(init?.method ?? 'GET', path, target.searchParams, init?.body ? JSON.parse(String(init.body)) : {});
    const busy = working.get(`${init?.method ?? 'GET'} ${path}`);
    // The page can give up waiting. The server does the work all the same.
    const answer = busy
      ? await new Promise<Response>((resolve, reject) => {
          busy.push(() => resolve(run()));
          init?.signal?.addEventListener('abort', () => reject(new DOMException('Aborted', 'AbortError')));
        })
      : run();
    if (lost.delete(`${init?.method ?? 'GET'} ${path}`)) throw new TypeError('Failed to fetch');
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
      /** The server starts this request ('POST /storage/refresh') but does nothing until `finish`. */
      work(request: string) {
        working.set(request, []);
      },
      finish(request: string) {
        const waiting = working.get(request);
        working.delete(request);
        waiting?.forEach((go) => go());
      },
      /** The server does the next one of these requests, but its answer never arrives. */
      lose(request: string) {
        lost.add(request);
      },
      /** The authors change the terms and questions. */
      changeForm() {
        formVersion += 1;
      },
      /** The next answers are not accepted. */
      refuseForm() {
        formFails = true;
      },
      /** Asking for the state of the access fails. */
      failAccess(on: boolean) {
        accessFails = on;
      },
      /** Deleting files, the refresh of the free space or the link fails. */
      fail(what: 'delete' | 'refresh' | 'link', on: boolean) {
        failing = { ...failing, [what]: on };
      },
      /** The authors decided. */
      decide(id: string, status: Access['status']) {
        asked.set(id, status);
      },
      /** How many answers are held back. */
      held: (request: string) => held.get(request)?.length ?? 0,
      streams: () => ({ open: streams.size, opened }),
      requests: [] as { method: string; path: string; query?: string; body: unknown }[],
    },
  });
}
