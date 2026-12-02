export type ParsedInput =
  | { kind: 'empty' }
  | { kind: 'text'; text: string }
  | { kind: 'model'; id: string; revision: string | null; explicit: boolean }
  | { kind: 'unsupported'; what: 'dataset' | 'space' | 'link' };

const SEGMENT = /^[A-Za-z0-9](?:[A-Za-z0-9._-]*[A-Za-z0-9_-])?$/;
// First path segments on the Hub that are pages, not owners.
const RESERVED = new Set([
  'api', 'assistants', 'autotrain', 'billing', 'blog', 'brand', 'buckets', 'changelog', 'chat', 'code-of-conduct',
  'collections', 'contact', 'content-policy', 'dashboard', 'datasets', 'discover', 'docs', 'enterprise', 'forgot',
  'front', 'hardware', 'inference', 'inference-api', 'inference-endpoints', 'inference-providers', 'jobs', 'join',
  'languages', 'learn', 'login', 'logout', 'mcp', 'metrics', 'models', 'new', 'new-dataset', 'new-space',
  'notifications', 'oauth', 'organizations', 'papers', 'posts', 'pricing', 'privacy', 'pro', 'search', 'security',
  'settings', 'spaces', 'storage', 'subscribe', 'support', 'tasks', 'terms-of-service', 'welcome',
]);
/** Parts of a model link that come before a revision. */
const WITH_REVISION = new Set(['blame', 'blob', 'commit', 'commits', 'raw', 'resolve', 'tree']);
/** Other pages of a model. */
const WITHOUT_REVISION = new Set(['discussions', 'edit', 'settings']);

function decode(part: string): string {
  try {
    return decodeURIComponent(part);
  } catch {
    return part;
  }
}

/** Understands a Hub link, `owner/name`, `owner/name@revision`, or plain search text. */
export function parseInput(raw: string): ParsedInput {
  const text = raw.trim();
  if (!text) return { kind: 'empty' };

  const link = /^(?:https?:\/\/)?((?:www\.)?huggingface\.co|hf\.co)(?:\/(.*))?$/i.exec(text);
  if (link) {
    const path = (link[2] ?? '').split(/[?#]/)[0] ?? '';
    const parts = path.split('/').filter(Boolean).map(decode);
    if (parts[0] === 'datasets') return { kind: 'unsupported', what: 'dataset' };
    if (parts[0] === 'spaces') return { kind: 'unsupported', what: 'space' };
    const [owner, name] = parts;
    if (!owner || RESERVED.has(owner.toLowerCase()) || !SEGMENT.test(owner)) {
      return { kind: 'unsupported', what: 'link' };
    }
    // Old models have no owner: huggingface.co/gpt2, huggingface.co/gpt2/tree/main
    const old = !name || WITH_REVISION.has(name) || WITHOUT_REVISION.has(name);
    if (!old && !SEGMENT.test(name)) return { kind: 'unsupported', what: 'link' };
    const [view, ...rest] = parts.slice(old ? 1 : 2);
    // Only these revisions have slashes in a link: refs/pr/1, refs/convert/parquet
    const revision = rest[0] === 'refs' ? rest.slice(0, 3).join('/') : rest[0];
    return {
      kind: 'model',
      id: old ? owner : `${owner}/${name}`,
      revision: (view && WITH_REVISION.has(view) && revision) || null,
      explicit: true,
    };
  }

  if (/^https?:\/\//i.test(text)) {
    return { kind: 'unsupported', what: 'link' };
  }

  const [ref, revision] = text.split('@', 2);
  const parts = (ref ?? '').split('/');
  if (parts.length === 2 && parts.every((part) => SEGMENT.test(part))) {
    return { kind: 'model', id: parts.join('/'), revision: revision || null, explicit: false };
  }
  return { kind: 'text', text };
}

export const hubUrl = (id: string, revision?: string | null): string =>
  `https://huggingface.co/${id}${revision && revision !== 'main' ? `/tree/${encodeURIComponent(revision)}` : ''}`;

/** `owner/` and `name`, so the owner can be drawn lighter. */
export function splitId(id: string): [string, string] {
  const slash = id.indexOf('/');
  return slash < 0 ? ['', id] : [id.slice(0, slash + 1), id.slice(slash + 1)];
}

