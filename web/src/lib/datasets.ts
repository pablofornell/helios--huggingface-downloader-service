// Dataset files and tags. Nothing here knows about weights or quantizations.
import type { ModelFile } from './api/types';
import { preset, samePaths, type Preset } from './files';

export type DataFormat = 'parquet' | 'csv' | 'json' | 'arrow' | 'text' | 'image' | 'audio' | 'video' | 'archive';
export type DataKind = DataFormat | 'doc' | 'other';

const FORMATS: [DataFormat, RegExp][] = [
  ['parquet', /\.(?:parquet|pq)$/],
  ['csv', /\.(?:csv|tsv)$/],
  ['json', /\.(?:json|jsonl|ndjson|geojson)$/],
  ['arrow', /\.(?:arrow|feather)$/],
  ['text', /\.txt$/],
  ['image', /\.(?:png|jpe?g|webp|gif|bmp|tiff?|svg)$/],
  ['audio', /\.(?:wav|mp3|flac|ogg|opus|m4a)$/],
  ['video', /\.(?:mp4|webm|mkv|avi|mov)$/],
  ['archive', /\.(?:tar|tgz|zip|7z|rar)$/],
];
/** Files that explain or load the data. They are small and go with every choice. */
const DOC = /^(?:readme|licen[cs]e|notice|copying|citation|datasheet|changelog)(?:\.txt)?$|^(?:dataset_infos?|dataset_dict|croissant|state)\.json$|\.(?:md|rst|py|ya?ml|toml|cff|bib)$/;
const PACKED = /\.(?:gz|zst|bz2|xz|lz4)$/;

export function dataKind(path: string): DataKind {
  const name = path.slice(path.lastIndexOf('/') + 1).toLowerCase();
  if (DOC.test(name)) return 'doc';
  const inner = name.replace(PACKED, '');
  for (const [format, pattern] of FORMATS) if (pattern.test(inner)) return format;
  return inner === name ? 'other' : 'archive';
}

type Split = 'train' | 'validation' | 'test';
const SPLIT = /(?:^|[-_. ])(?:(train|training)|(validation|valid|val|dev|eval)|(test|testing))(?=$|[-_. \d])/i;

function splitIn(text: string): Split | null {
  const found = SPLIT.exec(text);
  return !found ? null : found[1] ? 'train' : found[2] ? 'validation' : 'test';
}

/** The part of the data that the name of the file says, else the name of the nearest folder. */
export function dataSplit(path: string): Split | null {
  const parts = path.split('/');
  for (let i = parts.length - 1; i >= 0; i -= 1) {
    const found = splitIn(parts[i]!);
    if (found) return found;
  }
  return null;
}

/** All files, one file format, or one part such as `train`. Choices that change nothing are left out. */
export function dataPresets(files: ModelFile[]): Preset[] {
  const all = preset('all', 'all', files);
  all.recommended = files.length > 0;
  const docs: ModelFile[] = [];
  const formats = new Map<string, ModelFile[]>();
  const splits = new Map<string, ModelFile[]>();
  const put = (map: Map<string, ModelFile[]>, key: string, file: ModelFile) => {
    const list = map.get(key);
    if (list) list.push(file);
    else map.set(key, [file]);
  };
  for (const file of files) {
    const kind = dataKind(file.path);
    if (kind === 'doc') docs.push(file);
    if (kind === 'doc' || kind === 'other') continue;
    put(formats, kind, file);
    const split = dataSplit(file.path);
    if (split) put(splits, split, file);
  }
  const presets = [all];
  const add = (kind: 'format' | 'split', map: Map<string, ModelFile[]>, order: string[]) => {
    if (map.size < 2) return;
    for (const key of order) {
      const own = map.get(key);
      if (!own) continue;
      const one = preset(`${kind}:${key}`, kind, [...own, ...docs]);
      one.label = key;
      if (!presets.some((other) => samePaths(other.paths, one.paths))) presets.push(one);
    }
  };
  const bySize = [...formats].sort((a, b) => sum(b[1]) - sum(a[1])).map(([key]) => key);
  add('format', formats, bySize);
  add('split', splits, ['train', 'validation', 'test']);
  return presets;
}

const sum = (files: ModelFile[]): number => files.reduce((total, file) => total + file.size, 0);

/* ------------------------------------------------------------------ tags */

/** The values of tags such as `format:parquet`. */
export const tagValues = (tags: string[], name: string): string[] => [
  ...new Set(tags.filter((tag) => tag.startsWith(`${name}:`)).map((tag) => tag.slice(name.length + 1))),
];

/** `10M<n<100M` as `10M–100M`. Null when the authors do not say it. */
export function rowsOf(tags: string[]): string | null {
  const value = tagValues(tags, 'size_categories')[0];
  const range = /^([\d.]+[KMBT]?)<n<([\d.]+[KMBT]?)$/i.exec(value ?? '');
  if (range) return `${range[1]}–${range[2]}`;
  const less = /^n<([\d.]+[KMBT]?)$/i.exec(value ?? '');
  if (less) return `under ${less[1]}`;
  const more = /^n>([\d.]+[KMBT]?)$/i.exec(value ?? '');
  return more ? `over ${more[1]}` : null;
}
