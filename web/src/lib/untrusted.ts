// Text that strangers wrote, as Markdown with HTML in it. It becomes plain text with https links.
// The result is data for text nodes. It is never HTML.

export interface Part {
  text: string;
  /** Always https. */
  href?: string;
  /** Where the link goes, when the text does not say it. */
  host?: string;
}

export interface Block {
  kind: 'text' | 'heading' | 'item';
  /** The bullet or number of an item. */
  marker?: string;
  parts: Part[];
}

// Marks that cannot be in the input, because they are removed from it first.
const OPEN = '\u0001';
const MIDDLE = '\u0002';
const CLOSE = '\u0003';
const BREAK = '\u0004';

/** Control characters, and those that change the reading direction or show nothing. */
const HIDDEN = /[\u0000-\u0008\u000b\u000c\u000e-\u001f\u007f­​‎‏‪-‮⁠-⁤⁦-⁩﻿]/g;

const PARAGRAPHS = new Set(['p', 'div', 'ul', 'ol', 'table', 'tr', 'section', 'article', 'center', 'blockquote', 'details', 'summary', 'pre', 'hr']);
const INLINE = new Set([
  'b', 'strong', 'i', 'em', 'u', 's', 'del', 'ins', 'code', 'kbd', 'mark', 'span', 'small', 'big', 'sub', 'sup', 'font',
  'img', 'picture', 'source', 'video', 'audio', 'iframe', 'svg', 'path', 'input', 'button', 'form', 'label', 'abbr', 'cite', 'q', 'tbody', 'thead',
]);
const ENTITIES: Record<string, string> = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: ' ', copy: '©', reg: '®', trade: '™', ndash: '–', mdash: '—', hellip: '…', lsquo: '‘', rsquo: '’', ldquo: '“', rdquo: '”', sect: '§' };

const decode = (text: string): string =>
  text
    .replace(/&(?:#(\d{1,7})|#x([0-9a-f]{1,6})|([a-z]{2,8}));/gi, (whole, dec?: string, hex?: string, name?: string) => {
      if (name) return ENTITIES[name.toLowerCase()] ?? whole;
      const code = dec ? Number(dec) : parseInt(hex!, 16);
      return code > 0 && code <= 0x10ffff && !(code >= 0xd800 && code <= 0xdfff) ? String.fromCodePoint(code) : '';
    })
    .replace(HIDDEN, '');

/** An https address without a hidden user name, or null. */
export function safeUrl(raw: string | null | undefined): URL | null {
  const text = raw?.trim() ?? '';
  if (text.length > 2000 || !/^https:\/\//i.test(text)) return null;
  try {
    const url = new URL(text);
    return url.protocol === 'https:' && !url.username && !url.password ? url : null;
  } catch {
    return null;
  }
}

/** Removes everything from `open` to `close`. */
function cut(text: string, open: RegExp, close: RegExp): string {
  let out = '';
  let at = 0;
  for (;;) {
    open.lastIndex = at;
    const start = open.exec(text);
    if (!start) break;
    close.lastIndex = open.lastIndex;
    if (!close.exec(text)) break;
    out += text.slice(at, start.index);
    at = close.lastIndex;
  }
  return out + text.slice(at);
}

/** Tags become line breaks or nothing. An unknown tag, like `<your name>`, stays as text. */
function withoutTags(text: string): string {
  return text.replace(/<(\/?)([a-z][a-z0-9]{0,15})(\s[^<>]{0,2000})?\s?\/?>/gi, (whole, slash: string, tag: string, rest = '') => {
    const name = tag.toLowerCase();
    if (name === 'a') {
      if (slash) return CLOSE;
      const href = /\shref\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"']+))/i.exec(rest);
      return `${OPEN}${(href?.[1] ?? href?.[2] ?? href?.[3] ?? '').replace(/\s/g, '')}${MIDDLE}`;
    }
    if (name === 'br') return `${BREAK}\n`;
    if (name === 'li') return slash ? '\n' : '\n- ';
    if (/^h[1-6]$/.test(name)) return slash ? '\n\n' : '\n\n# ';
    if (name === 'td' || name === 'th') return ' ';
    if (PARAGRAPHS.has(name)) return '\n\n';
    return INLINE.has(name) ? '' : whole;
  });
}

const plain = (text: string): string =>
  decode(
    text
      .replace(/[\u0001-\u0003]/g, '')
      .replaceAll(BREAK, '\n')
      .replace(/(?<![\w*])\*([^*\s][^*\n]*)\*(?![\w*])/g, '$1')
      .replace(/(?<!\w)__([^_\n]+)__(?!\w)/g, '$1')
      .replace(/(?<!\w)_([^_\s][^_\n]*)_(?!\w)/g, '$1')
      .replace(/`{1,8}([^`]+)`{1,8}/g, '$1')
      .replace(/\\([\\`*_{}[\]()#+.!>~|-])/g, '$1'),
  );

/** The text is the host of the address, or an address there. */
function saysHost(text: string, url: URL): boolean {
  const rest = text.toLowerCase().replace(/^https:\/\//, '');
  return rest.startsWith(url.host) && /^(?:[/?#]|$)/.test(rest.slice(url.host.length));
}

function link(label: string, target: string): Part {
  const text = plain(label).trim();
  const url = safeUrl(decode(target));
  if (!url) return { text: /^http:\/\//i.test(target) ? `${text} (${target})` : text };
  if (!text) return { text: url.href, href: url.href };
  const told = saysHost(text, url);
  return told ? { text, href: url.href } : { text, href: url.href, host: url.host };
}

const LINK =
  /\u0001([^\u0001-\u0003]*)\u0002([^\u0001-\u0003]*)\u0003|!\[([^\]\n]{0,300})\]\([^()\s]{0,2000}\)|\[([^[\]]{1,300})\]\(\s?<?([^\s()<>\u0001-\u0003]{1,2000})>?(?:\s"[^"\n]{0,200}")?\s?\)|https:\/\/[^\s<>"`\u0001-\u0004]{1,2000}/gi;

/** Marks that end a sentence, not an address. */
const AFTER = ".,;:!?)]'*_";

function inline(source: string): Part[] {
  const text = source.replace(/\*\*([^*\n]+)\*\*/g, '$1');
  const parts: Part[] = [];
  const add = (part: Part) => part.text && parts.push(part);
  let at = 0;
  for (const match of text.matchAll(LINK)) {
    add({ text: plain(text.slice(at, match.index)) });
    at = match.index + match[0].length;
    const [whole, htmlHref, htmlLabel, image, label, href] = match;
    if (htmlHref !== undefined) add(link(htmlLabel ?? '', htmlHref));
    else if (image !== undefined) add({ text: plain(image) });
    else if (label !== undefined) add(link(label, href!));
    else {
      let end = whole.length;
      while (end > 0 && AFTER.includes(whole[end - 1]!)) end -= 1;
      const bare = whole.slice(0, end);
      const url = safeUrl(decode(bare));
      // Letters that only look like others are shown in their real form.
      if (!url) add({ text: bare });
      else add({ text: saysHost(bare, url) ? decode(bare) : url.href, href: url.href });
      add({ text: whole.slice(bare.length) });
    }
  }
  add({ text: plain(text.slice(at)) });
  return parts;
}

export function readUntrusted(raw: string): Block[] {
  let text = raw.replace(/\r\n?/g, '\n').replace(HIDDEN, '').replace(/[^\S\n]{3,}/g, '  ');
  text = cut(text, /<!--/g, /-->/g);
  text = cut(text, /<script\b/gi, /<\/script\s?>/gi);
  text = cut(text, /<style\b/gi, /<\/style\s?>/gi);
  text = withoutTags(text);

  const blocks: Block[] = [];
  let lines = '';
  let kind: Block['kind'] = 'text';
  let marker: string | undefined;
  let fenced = false;
  const flush = () => {
    let end = lines.length;
    while (end > 0 && (lines[end - 1] === BREAK || lines[end - 1] === ' ')) end -= 1;
    const parts = inline(lines.slice(0, end));
    if (parts.some((part) => part.text.trim())) blocks.push({ kind, marker, parts });
    lines = '';
    kind = 'text';
    marker = undefined;
  };
  for (const full of text.split('\n')) {
    const line = full.trim().replace(/^(?:>\s?)+/, '');
    if (/^(?:```|~~~)/.test(line)) {
      flush();
      fenced = !fenced;
      continue;
    }
    if (!line || line === BREAK) {
      if (line) lines += BREAK;
      else flush();
      continue;
    }
    if (!fenced) {
      if (/^([-*_=])(?:\s?\1){2,}$/.test(line)) {
        flush();
        continue;
      }
      const heading = /^#{1,6}\s+(.*)$/.exec(line);
      if (heading) {
        flush();
        kind = 'heading';
        lines = heading[1]!.replace(/\s#+$/, '');
        flush();
        continue;
      }
      const item = /^([-*+]|\d{1,3}[.)])\s+(.*)$/.exec(line);
      if (item) {
        flush();
        kind = 'item';
        marker = /\d/.test(item[1]!) ? item[1] : '•';
        lines = item[2]!;
        if (full.endsWith('  ')) lines += BREAK;
        continue;
      }
    }
    lines += (lines && !lines.endsWith(BREAK) ? ' ' : '') + line.replace(/\\$/, BREAK);
    if (fenced || full.endsWith('  ') || line.startsWith('|')) lines += BREAK;
  }
  flush();
  return blocks;
}

/** For a title or a button: the words only, in one line. */
export const untrustedLine = (raw: string | null | undefined): string =>
  readUntrusted(raw ?? '')
    .map((block) => block.parts.map((part) => part.text).join(''))
    .join(' ')
    .replace(/\s+/g, ' ')
    .trim();
