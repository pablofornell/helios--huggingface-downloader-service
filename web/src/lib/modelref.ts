export type ParsedInput =
  | { kind: 'empty' }
  | { kind: 'text'; text: string }
  | { kind: 'model'; id: string; revision: string | null; explicit: boolean }
  | { kind: 'unsupported'; what: 'dataset' | 'space' | 'link' };

const SEGMENT = /^[A-Za-z0-9](?:[A-Za-z0-9._-]*[A-Za-z0-9_-])?$/;
// First path segments on the Hub that are pages, not owners.
const RESERVED = new Set([
  'api', 'blog', 'collections', 'docs', 'enterprise', 'join', 'learn', 'login', 'models',
  'new', 'organizations', 'papers', 'pricing', 'search', 'settings', 'tasks', 'posts',
]);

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
    const [owner, name, view, ...rest] = parts;
    if (!owner || RESERVED.has(owner) || !SEGMENT.test(owner)) {
      return { kind: 'unsupported', what: 'link' };
    }
    if (!name) return { kind: 'unsupported', what: 'link' };
    // Old models have no owner: huggingface.co/gpt2/tree/main
    if (name === 'tree' || name === 'blob' || name === 'resolve') {
      return { kind: 'model', id: owner, revision: view ?? null, explicit: true };
    }
    if (!SEGMENT.test(name)) return { kind: 'unsupported', what: 'link' };
    const hasRevision = view === 'tree' || view === 'blob' || view === 'resolve' || view === 'commit';
    return {
      kind: 'model',
      id: `${owner}/${name}`,
      revision: hasRevision ? (rest[0] ?? null) : null,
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

