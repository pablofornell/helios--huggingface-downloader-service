// A small Hugging Face Hub for tests, with models and datasets: search with cursors, info with blobs, and resolve
// links. LFS files redirect to a second origin (the CDN), as on the real Hub.
import { createCipheriv, createHash } from 'node:crypto';
import { createServer } from 'node:http';

const hex = (algorithm, ...parts) => {
  const hash = createHash(algorithm);
  for (const part of parts) hash.update(part);
  return hash.digest('hex');
};

const gitBlob = (data) => hex('sha1', `blob ${data.length}\0`, data);

/** The same name gives the same bytes in every run. */
export function bytesFor(name, size) {
  const key = createHash('md5').update(name).digest();
  return createCipheriv('aes-128-ctr', key, Buffer.alloc(16)).update(Buffer.alloc(size));
}

function makeFile(path, content) {
  const data = Buffer.isBuffer(content) ? content : typeof content === 'number' ? bytesFor(path, content) : Buffer.from(content);
  const lfs = typeof content === 'number';
  const sha256 = hex('sha256', data);
  const pointer = Buffer.from(`version https://git-lfs.github.com/spec/v1\noid sha256:${sha256}\nsize ${data.length}\n`);
  return { path, data, lfs, sha256, blobId: gitBlob(lfs ? pointer : data), pointerSize: pointer.length };
}

/**
 * @param {string} id
 * @param {Record<string, number | string>} files A number is the size of an LFS file, a text is a small file.
 */
function makeModel(id, files, extra = {}, kind = 'model') {
  return {
    id,
    /** The place in the addresses of the Hub, and below the download folder. */
    folder: kind === 'dataset' ? `datasets/${id}` : id,
    downloads: 10,
    likes: 1,
    lastModified: '2026-01-02T03:04:05.000Z',
    ...(kind === 'dataset' ? { disabled: false, description: 'Rows.' } : { pipeline_tag: 'text-generation', library_name: 'transformers' }),
    tags: [],
    gated: false,
    private: false,
    commit: hex('sha1', `commit ${kind === 'dataset' ? 'datasets/' : ''}${id}`),
    /** Other revisions that the Hub knows: name to commit. */
    revisions: {},
    /** The metadata of the model card, with the access form. */
    card: {},
    /** The state of the access of every token. */
    access: 'granted',
    /** The access forms that were sent. */
    asked: [],
    ...extra,
    files: Object.entries(files).map(([path, content]) => makeFile(path, content)),
  };
}

const listen = (server, port) =>
  new Promise((resolve, reject) => {
    server.once('error', reject);
    server.listen(port, '127.0.0.1', () => resolve(undefined));
  });

const close = (server) =>
  new Promise((resolve) => {
    server.close(() => resolve(undefined));
    server.closeAllConnections();
  });

export async function startHub({ port, cdnPort }) {
  const base = `http://127.0.0.1:${port}`;
  const cdnBase = `http://127.0.0.1:${cdnPort}`;
  const models = new Map();
  const datasets = new Map();
  const listOf = (kind) => (kind === 'datasets' ? datasets : models);
  const renamed = new Map();
  const blobs = new Map();

  const hub = {
    base,
    cdnBase,
    models,
    datasets,
    /** Old name to new name; the Hub answers with a redirect. */
    renamed,
    /** Bytes per second of each file transfer. Null means no limit. Can change at any time. */
    speed: null,
    /**
     * Failures, all off at first:
     * api: status of every API call. resolve: status of every resolve link. cdn: status of the CDN.
     * drop: the CDN closes the connection after this many bytes. corrupt: the CDN sends wrong bytes.
     * match: only files whose path has this text fail.
     */
    fail: { api: 0, resolve: 0, cdn: 0, drop: 0, corrupt: false, match: '' },
    /** Tokens that the Hub knows, with the user name. Each one that is not here is refused by whoami. */
    users: new Map(),
    /** Every request that arrived. */
    log: [],
    /** Transfers that run now, and the most at one time. */
    transfers: 0,
    maxTransfers: 0,

    add(id, files, extra) {
      const model = makeModel(id, files, extra);
      models.set(id, model);
      for (const file of model.files) if (file.lfs) blobs.set(file.sha256, file);
      return model;
    },
    changeCard(model, card) {
      model.card = card;
      model.commit = hex('sha1', `${model.commit} again`);
    },
    addDataset(id, files, extra) {
      const dataset = makeModel(id, files, extra, 'dataset');
      datasets.set(id, dataset);
      for (const file of dataset.files) if (file.lfs) blobs.set(file.sha256, file);
      return dataset;
    },
    heal() {
      hub.fail = { api: 0, resolve: 0, cdn: 0, drop: 0, corrupt: false, match: '' };
    },
    async stop() {
      await Promise.all([close(api), close(cdn)]);
    },
  };

  const json = (response, status, body, headers = {}) => {
    response.writeHead(status, { 'Content-Type': 'application/json', ...headers });
    response.end(JSON.stringify(body));
  };
  const hits = (path) => path.includes(hub.fail.match);
  const refuse = (response, status) => json(response, status, { error: 'failure switch' }, status === 429 ? { 'Retry-After': '2' } : {});

  function search(kind, url, response) {
    const get = (name) => url.searchParams.get(name);
    const needle = (get('search') ?? '').toLowerCase();
    const list = [...listOf(kind).values()]
      .filter((model) => model.id.toLowerCase().includes(needle))
      .filter((model) => !get('pipeline_tag') || model.pipeline_tag === get('pipeline_tag'))
      .filter((model) => url.searchParams.getAll('filter').every((tag) => model.tags.includes(tag)));
    const sort = get('sort');
    if (sort === 'downloads' || sort === 'likes') list.sort((a, b) => b[sort] - a[sort]);
    const start = Number(Buffer.from(get('cursor') ?? '', 'base64').toString() || 0);
    const limit = Number(get('limit') ?? 30);
    const headers = {};
    if (start + limit < list.length) {
      const next = new URL(url);
      next.searchParams.set('cursor', Buffer.from(String(start + limit)).toString('base64'));
      headers.Link = `<${next}>; rel="next"`;
    }
    const items = list.slice(start, start + limit).map(({ files, commit, revisions, card, access, asked, folder, ...model }) => ({
      _id: commit.slice(0, 24),
      ...model,
      author: model.id.includes('/') ? model.id.split('/')[0] : undefined,
    }));
    json(response, 200, items, headers);
  }

  function resolveCommit(model, revision) {
    if (revision === 'main' || revision === model.commit) return model.commit;
    const known = model.revisions[revision] ?? Object.values(model.revisions).find((commit) => commit === revision);
    return known ?? null;
  }

  function info(response, kind, id, revision, blobsWanted) {
    const model = listOf(kind).get(id);
    // Without a token the real Hub answers 401 for a model that does not exist.
    if (!model) return json(response, 401, { error: 'Invalid username or password.' });
    const commit = resolveCommit(model, revision);
    if (!commit) return json(response, 404, { error: 'Invalid rev id' });
    const { files, commit: _commit, revisions, card, access, asked, folder, ...rest } = model;
    json(response, 200, {
      ...rest,
      cardData: card,
      author: id.includes('/') ? id.split('/')[0] : undefined,
      sha: commit,
      siblings: files.map((file) => ({
        rfilename: file.path,
        ...(blobsWanted
          ? {
              size: file.data.length,
              blobId: file.blobId,
              ...(file.lfs ? { lfs: { sha256: file.sha256, size: file.data.length, pointerSize: file.pointerSize } } : {}),
            }
          : {}),
      })),
    });
  }

  /** Sends the file, with Range support, at `hub.speed`. */
  async function send(request, response, file, { cdn }) {
    const size = file.data.length;
    const range = /^bytes=(\d+)-(\d*)$/.exec(request.headers.range ?? '');
    const start = range ? Number(range[1]) : 0;
    const end = range?.[2] ? Math.min(Number(range[2]), size - 1) : size - 1;
    if (range && start >= size) {
      response.writeHead(416, { 'Content-Range': `bytes */${size}` }).end();
      return;
    }
    response.writeHead(range ? 206 : 200, {
      'Content-Type': 'application/octet-stream',
      'Content-Length': end - start + 1,
      'Accept-Ranges': 'bytes',
      ...(range ? { 'Content-Range': `bytes ${start}-${end}/${size}` } : {}),
    });
    const failing = cdn && hits(file.path);
    let counted = true;
    // Ends before the last bytes leave, because the server may start its next file at once.
    const uncount = () => {
      if (counted) hub.transfers -= 1;
      counted = false;
    };
    hub.transfers += 1;
    hub.maxTransfers = Math.max(hub.maxTransfers, hub.transfers);
    try {
      let at = start;
      while (at <= end) {
        if (response.destroyed) return;
        if (failing && hub.fail.drop && at - start >= hub.fail.drop) {
          response.destroy();
          return;
        }
        const step = hub.speed == null ? 1 << 20 : Math.max(1, Math.round(hub.speed / 20));
        const part = Buffer.from(file.data.subarray(at, Math.min(at + step, end + 1)));
        if (failing && hub.fail.corrupt) part[0] ^= 0xff;
        at += part.length;
        if (at > end) uncount();
        if (!response.write(part)) {
          await new Promise((next) => {
            const go = () => {
              response.off('drain', go).off('close', go);
              next(undefined);
            };
            response.on('drain', go).on('close', go);
          });
        }
        if (hub.speed != null && at <= end) await new Promise((next) => setTimeout(next, 50));
      }
      response.end();
    } finally {
      uncount();
    }
  }

  const note = (request, origin) => {
    const url = new URL(request.url, origin === 'hub' ? base : cdnBase);
    hub.log.push({ origin, method: request.method, path: decodeURIComponent(url.pathname), range: request.headers.range ?? null, token: request.headers.authorization ?? null });
    return url;
  };

  const RESTRICTED = {
    none: 'Access to this model is restricted and you are not in the authorized list.',
    pending: 'Your request to access this model is awaiting a review from the repo authors.',
    rejected: 'Your request to access this model has been rejected by the repo authors.',
  };

  async function ask(request, response, model) {
    const body = await new Promise((resolve) => {
      let text = '';
      request.on('data', (part) => (text += part)).on('end', () => resolve(text));
    });
    if (!request.headers.authorization) return response.writeHead(302, { Location: '/login' }).end();
    model.asked.push(JSON.parse(body));
    model.access = model.gated === 'auto' ? 'granted' : 'pending';
    response.writeHead(303, { Location: `/${model.folder}` }).end();
  }

  const api = createServer((request, response) => {
    const url = note(request, 'hub');
    const path = url.pathname.split('/').filter(Boolean).map(decodeURIComponent);
    if (path[0] === 'api') {
      if (hub.fail.api) return refuse(response, hub.fail.api);
      if (path[1] === 'whoami-v2') {
        const name = hub.users.get(request.headers.authorization?.replace('Bearer ', ''));
        return name ? json(response, 200, { type: 'user', name }) : json(response, 401, { error: 'Invalid username or password.' });
      }
      if (path.length === 2) return search(path[1], url, response);
      if (!path.includes('revision')) return info(response, path[1], path.slice(2).join('/'), 'main', false);
      const at = path.indexOf('revision');
      const id = path.slice(2, at).join('/');
      const to = renamed.get(id);
      if (to) return response.writeHead(307, { Location: `/api/models/${to}/revision/${path[at + 1]}${url.search}` }).end();
      return info(response, path[1], id, path[at + 1], url.searchParams.get('blobs') === 'true');
    }
    const list = listOf(path[0]);
    if (list === datasets) path.shift();
    if (request.method === 'POST' && path.at(-1) === 'ask-access') return void ask(request, response, list.get(path.slice(0, -1).join('/')));
    const at = path.indexOf('resolve');
    const model = list.get(path.slice(0, at).join('/'));
    const file = model && resolveCommit(model, path[at + 1]) ? model.files.find((other) => other.path === path.slice(at + 2).join('/')) : null;
    if (!file) return json(response, 404, { error: 'Entry not found' });
    if (hub.fail.resolve && hits(file.path)) return refuse(response, hub.fail.resolve);
    if (model.gated && !request.headers.authorization) return json(response, 401, { error: `Access to model ${model.id} is restricted.` });
    if (model.gated && model.access !== 'granted') {
      const message = RESTRICTED[model.access];
      return json(response, 403, { error: message }, { 'X-Error-Code': 'GatedRepo', 'X-Error-Message': message });
    }
    if (!file.lfs) return void send(request, response, file, { cdn: false });
    response.writeHead(302, { Location: `${cdnBase}/blobs/${file.sha256}?X-Signature=${Date.now()}` }).end();
  });

  const cdn = createServer((request, response) => {
    const url = note(request, 'cdn');
    const file = blobs.get(url.pathname.split('/').at(-1));
    if (!file || !url.searchParams.has('X-Signature')) return void response.writeHead(403).end();
    if (hub.fail.cdn && hits(file.path)) return refuse(response, hub.fail.cdn);
    void send(request, response, file, { cdn: true });
  });

  await Promise.all([listen(api, port), listen(cdn, cdnPort)]);
  return hub;
}
