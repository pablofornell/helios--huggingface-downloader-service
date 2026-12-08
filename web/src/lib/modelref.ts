import type { RepoKind } from './api/types';

/** A model or a dataset on the Hub. `explicit`: the text can only mean this, so it is no search. */
export interface RepoRef {
  kind: RepoKind;
  id: string;
  revision: string | null;
  explicit: boolean;
}

export type ParsedInput =
  | { kind: 'empty' }
  | { kind: 'text'; text: string }
  | RepoRef
  | { kind: 'unsupported'; what: 'space' | 'link' };

export const isRepo = (parsed: ParsedInput): parsed is RepoRef => parsed.kind === 'model' || parsed.kind === 'dataset';

const SEGMENT = /^\w(?:[\w.-]*[\w-])?$/;
const HUB = /^(?:(?:https?:)?\/\/)?(?:www\.)?(?:huggingface\.co|hf\.co)(?:\/([^?#]*))?(?:[?#].*)?$/is;
// First path segments on the Hub that are pages, not owners.
const RESERVED = new Set([
  'api', 'assistants', 'autotrain', 'billing', 'blog', 'brand', 'buckets', 'changelog', 'chat', 'code-of-conduct',
  'collections', 'contact', 'content-policy', 'dashboard', 'datasets', 'discover', 'docs', 'enterprise', 'forgot',
  'front', 'hardware', 'inference', 'inference-api', 'inference-endpoints', 'inference-providers', 'jobs', 'join',
  'languages', 'learn', 'login', 'logout', 'mcp', 'metrics', 'models', 'new', 'new-dataset', 'new-space',
  'notifications', 'oauth', 'organizations', 'papers', 'posts', 'pricing', 'privacy', 'pro', 'search', 'security',
  'settings', 'spaces', 'storage', 'subscribe', 'support', 'tasks', 'terms-of-service', 'welcome',
]);
/** Parts of a link that come before a revision. */
const WITH_REVISION = new Set(['blame', 'blob', 'commit', 'commits', 'raw', 'resolve', 'tree']);
/** Other pages of a repository. */
const DATASET_PAGES = new Set(['embed', 'sql-console', 'viewer']);
const WITHOUT_REVISION = new Set(['discussions', 'edit', 'settings', 'upload', ...DATASET_PAGES]);

function decode(part: string): string {
  try {
    return decodeURIComponent(part);
  } catch {
    return part;
  }
}

/** A web address, of the Hub or not. */
const isLink = (text: string): boolean => HUB.test(text.trim()) || /^(?:https?:)?\/\//i.test(text.trim());

/** `owner/name`, `name` and what can follow them in the address of a page. */
function readPath(kind: RepoKind, parts: string[]): RepoRef | null {
  const [owner, second] = parts;
  if (!owner || !SEGMENT.test(owner)) return null;
  // Some old repositories have no owner: huggingface.co/gpt2, huggingface.co/datasets/squad/tree/main
  const single = !second || WITH_REVISION.has(second) || WITHOUT_REVISION.has(second);
  // huggingface.co/owner/viewer is no page of a model, so it does not mean a model without an owner.
  if (kind === 'model' && second && DATASET_PAGES.has(second)) return null;
  const name = single ? null : second.replace(/\.git$/, '');
  if (name !== null && !SEGMENT.test(name)) return null;
  const [view, ...rest] = parts.slice(single ? 1 : 2);
  // Only these revisions have slashes in a link: refs/pr/1, refs/convert/parquet
  const revision = rest[0] === 'refs' ? rest.slice(0, 3).join('/') : rest[0];
  return {
    kind,
    id: name === null ? owner : `${owner}/${name}`,
    revision: (view && WITH_REVISION.has(view) && revision) || null,
    explicit: true,
  };
}

const split = (path: string): string[] => path.split('/').filter(Boolean).map(decode);

/**
 * Understands a Hub link, `datasets/owner/name`, `owner/name`, `owner/name@revision` and plain search
 * text. `owner/name` alone can be both: `usual` says which one it means.
 */
export function parseInput(raw: string, usual: RepoKind = 'model'): ParsedInput {
  const text = raw.trim();
  if (!text) return { kind: 'empty' };

  const link = HUB.exec(text);
  if (link) {
    const parts = split(link[1] ?? '');
    if (parts[0] === 'spaces') return { kind: 'unsupported', what: 'space' };
    const found =
      parts[0] === 'datasets'
        ? readPath('dataset', parts.slice(1))
        : RESERVED.has(parts[0]?.toLowerCase() ?? '')
          ? null
          : readPath('model', parts);
    return found ?? { kind: 'unsupported', what: 'link' };
  }
  if (isLink(text)) return { kind: 'unsupported', what: 'link' };

  const [ref = '', revision = null] = text.split('@', 2);
  const parts = ref.split('/');
  if (parts.length > 1 && !/\s/.test(ref)) {
    if (parts[0] === 'spaces') return { kind: 'unsupported', what: 'space' };
    if (parts[0] === 'datasets') {
      const found = readPath('dataset', split(ref).slice(1));
      return found ? { ...found, revision: revision || found.revision } : { kind: 'text', text };
    }
  }
  if (parts.length === 2 && parts.every((part) => SEGMENT.test(part))) {
    return { kind: usual, id: parts.join('/'), revision: revision || null, explicit: false };
  }
  return { kind: 'text', text };
}

/**
 * What a paste means: the repository to open now, or null to let the text in. Pasting into other text
 * opens nothing, except when it completes one link.
 */
export function pastedRepo(event: ClipboardEvent, usual: RepoKind = 'model'): RepoRef | null {
  const box = event.currentTarget as HTMLInputElement;
  const pasted = event.clipboardData?.getData('text') ?? '';
  const before = box.value.slice(0, box.selectionStart ?? 0);
  const after = box.value.slice(box.selectionEnd ?? box.value.length);
  const whole = parseInput(before + pasted + after, usual);
  if (!isRepo(whole) || !whole.explicit) return null;
  if ((before + after).trim() === '') return whole;
  return isLink(before + pasted + after) && !isLink(pasted) ? whole : null;
}

/** A link that is dropped on a box takes the place of its text. */
export function droppedLink(event: DragEvent): string | null {
  const data = event.dataTransfer;
  const text = (data?.getData('text/uri-list') || data?.getData('text/plain') || '').split('\n')[0]!.trim();
  const parsed = parseInput(text);
  return parsed.kind === 'unsupported' || (isRepo(parsed) && parsed.explicit) ? text : null;
}

/** The address on the Hub after huggingface.co/. */
export const hubPath = (kind: RepoKind, id: string): string => (kind === 'dataset' ? `datasets/${id}` : id);

export const hubUrl = (kind: RepoKind, id: string, revision?: string | null): string =>
  `https://huggingface.co/${hubPath(kind, id)}${revision && revision !== 'main' ? `/tree/${encodeURIComponent(revision)}` : ''}`;

/** The page of a user or an organization on the Hub. */
export const hubAuthorUrl = (name: string): string => `https://huggingface.co/${encodeURIComponent(name)}`;

/** A single word that can be the name of a user or an organization on the Hub. */
export const isAuthorName = (text: string): boolean => {
  const name = text.trim();
  // The server refuses `..` in a name.
  return SEGMENT.test(name) && !name.includes('..') && !RESERVED.has(name.toLowerCase());
};

/** Where the files of a repository go, below the download folder. */
export const folderOf = hubPath;

/** A model and a dataset can have the same id. */
export const repoKey = (kind: RepoKind, id: string): string => `${kind}:${id}`;

/** `owner/` and `name`, so the owner can be drawn lighter. */
export function splitId(id: string): [string, string] {
  const slash = id.indexOf('/');
  return slash < 0 ? ['', id] : [id.slice(0, slash + 1), id.slice(slash + 1)];
}
