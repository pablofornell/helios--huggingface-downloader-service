// What the data preview knows about Parquet types and cells. Nothing here draws.
import type { BytesCell, Cell, JobFile, ListCell, PreviewColumn, TextCell } from './api/types';
import { byPath } from './files';
import { bytes } from './format';

/** Groups of types. Each group has an icon and a color in the grid. */
export type Family = 'text' | 'number' | 'time' | 'bool' | 'nested' | 'binary' | 'other';

export function family(type: string): Family {
  const t = type.trim().toLowerCase();
  if (/^(?:large_|fixed_size_)?(?:list|struct|map|union)\b/.test(t)) return 'nested';
  if (/^(?:string|large_string|utf8|large_utf8|json|enum|dictionary)/.test(t)) return 'text';
  if (/^(?:u?int\d*|float\d*|double|half|decimal)/.test(t)) return 'number';
  if (/^(?:date|time|timestamp|duration|interval)/.test(t)) return 'time';
  if (/^bool/.test(t)) return 'bool';
  if (/binary|bytes|uuid/.test(t)) return 'binary';
  return 'other';
}

/** Text colors from the tag tokens. The type name is always written too. */
export const FAMILY_TONE: Record<Family, string> = {
  text: 'text-tag-text',
  number: 'text-tag-audio',
  time: 'text-tag-vision',
  bool: 'text-tag-multi',
  nested: 'text-sun-ink',
  binary: 'text-ink-3',
  other: 'text-ink-3',
};

const DEFAULT_WIDTH: Record<Family, number> = {
  text: 280,
  number: 128,
  time: 240,
  bool: 104,
  nested: 248,
  binary: 168,
  other: 160,
};

export const MIN_WIDTH = 72;
export const MAX_WIDTH = 900;

/** A start width that fits the type and, up to a limit, the name. */
export function defaultWidth(column: PreviewColumn): number {
  const base = /^date/.test(column.type) && !/^date\w*\[/.test(column.type) ? 128 : DEFAULT_WIDTH[family(column.type)];
  const name = Math.min(320, column.name.length * 8.5 + 64);
  return Math.round(Math.max(base, name));
}

export const PAGE_SIZES = [25, 50, 100, 200] as const;

/** The server writes this where a value is too deep or its answer was full. */
export const OMITTED = '…';
export const DEFAULT_PAGE_SIZE = 50;

/** Complete Parquet files of a job (also those that were already there), in natural order. */
export function parquetFiles(files: readonly JobFile[]): string[] {
  return files
    .filter((file) => (file.state === 'done' || file.state === 'skipped') && /\.(?:parquet|pq)$/i.test(file.path))
    .map((file) => file.path)
    .sort(byPath.compare);
}

/* ------------------------------------------------------------------ cells */

const isObject = (cell: Cell): cell is { [key: string]: Cell } =>
  typeof cell === 'object' && cell !== null && !Array.isArray(cell);

// Own keys only: a struct field can be named like anything on Object.prototype.
const own = (cell: { [key: string]: Cell }, key: string): Cell | undefined => (Object.hasOwn(cell, key) ? cell[key] : undefined);

export const isBytes = (cell: Cell): cell is BytesCell => isObject(cell) && typeof own(cell, '$bytes') === 'number';
export const isText = (cell: Cell): cell is TextCell =>
  isObject(cell) && typeof own(cell, '$text') === 'string' && typeof own(cell, 'length') === 'number';
export const isList = (cell: Cell): cell is ListCell =>
  isObject(cell) && Array.isArray(own(cell, '$list')) && typeof own(cell, 'length') === 'number';

/** True when the server sent only a part of the value. */
export const isCut = (cell: Cell): boolean => isText(cell) || isList(cell);

/** `image/png` becomes PNG. Without a type: null. */
export function mimeLabel(mime: string | null): string | null {
  if (!mime || mime === 'application/octet-stream') return null;
  const sub = mime.split('/')[1] ?? mime;
  return sub.replace(/^x-/, '').replace(/\+.*$/, '').replace(/^jpeg$/, 'jpg').toUpperCase();
}

export const isImage = (cell: BytesCell): boolean => Boolean(cell.mime?.startsWith('image/'));
export const isAudio = (cell: BytesCell): boolean => Boolean(cell.mime?.startsWith('audio/'));

/** Kind and size of binary data, for example `PNG · 2.05 KB`. */
export function bytesLabel(cell: BytesCell, binary: string): string {
  return `${mimeLabel(cell.mime) ?? binary} · ${bytes(cell.$bytes)}`;
}

const SHORT = 48;
const LONG = 240;

function quote(text: string, cut = false): string {
  const short = text.length > SHORT ? `${text.slice(0, SHORT)}…` : cut ? `${text}…` : text;
  return JSON.stringify(short);
}

/** A one-line preview of a list or a struct: `[1, 2, 3]`, `{lang: "en", tokens: 42}`. */
export function summary(cell: Cell, binary = 'binary'): string {
  let out = '';
  const write = (value: Cell, depth: number): void => {
    if (out.length > LONG) return;
    if (value === null || typeof value === 'boolean' || typeof value === 'number') out += String(value);
    else if (typeof value === 'string') out += depth === 0 || value === OMITTED ? value : quote(value);
    else if (isText(value)) out += quote(value.$text, true);
    else if (isBytes(value)) out += `<${bytesLabel(value, binary)}>`;
    else if (Array.isArray(value) || isList(value)) {
      const items = Array.isArray(value) ? value : value.$list;
      const more = !Array.isArray(value) && value.length > items.length;
      out += '[';
      items.forEach((item, i) => {
        if (out.length > LONG) return;
        if (i) out += ', ';
        write(item, depth + 1);
      });
      out += more || out.length > LONG ? ', …]' : ']';
    } else {
      out += '{';
      Object.entries(value).forEach(([key, item], i) => {
        if (out.length > LONG) return;
        if (i) out += ', ';
        out += `${key}: `;
        write(item, depth + 1);
      });
      out += out.length > LONG ? ', …}' : '}';
    }
  };
  write(cell, 0);
  return out.length > LONG + 40 ? `${out.slice(0, LONG + 40)}…` : out;
}

/** How many items a list has, also when it was cut. Null for other values. */
export function itemCount(cell: Cell): number | null {
  if (Array.isArray(cell)) return cell.length;
  if (isList(cell)) return cell.length;
  return null;
}

/** The value as plain JSON: cut values end with "…" and binary data is a short note. */
function plain(cell: Cell, binary: string): unknown {
  if (cell === null || typeof cell !== 'object') return cell;
  if (isText(cell)) return `${cell.$text}…`;
  if (isBytes(cell)) return `<${bytesLabel(cell, binary)}>`;
  if (isList(cell)) return [...cell.$list.map((item) => plain(item, binary)), '…'];
  if (Array.isArray(cell)) return cell.map((item) => plain(item, binary));
  return Object.fromEntries(Object.entries(cell).map(([key, value]) => [key, plain(value, binary)]));
}

export const pretty = (cell: Cell, binary = 'binary'): string => JSON.stringify(plain(cell, binary), null, 2);

/** What Copy puts on the clipboard. */
export function copyText(cell: Cell, binary = 'binary'): string {
  if (cell === null) return 'null';
  if (typeof cell === 'string') return cell;
  if (typeof cell !== 'object') return String(cell);
  if (isText(cell)) return cell.$text;
  return pretty(cell, binary);
}

/** All bytes of the columns on disk and uncompressed. Null when the file does not say. */
export function sizes(columns: readonly PreviewColumn[]): { disk: number; full: number } | null {
  let disk = 0;
  let full = 0;
  for (const column of columns) {
    if (column.compressed_bytes == null || column.uncompressed_bytes == null) continue;
    disk += column.compressed_bytes;
    full += column.uncompressed_bytes;
  }
  return disk > 0 && full > 0 ? { disk, full } : null;
}

/** The first row of the page that holds this row, all from 0. */
export const pageStart = (row: number, size: number): number => Math.max(0, Math.floor(row / size) * size);
