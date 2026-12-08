import type { Cell, Job, JobFile, ModelDetail, ModelFile, ModelSummary, Preview, PreviewColumn, RepoKind } from '../lib/api/types';

export const NOW = Date.now();
export const ago = (minutes: number): string => new Date(NOW - minutes * 60_000).toISOString();
const GB = 1e9;
const MB = 1e6;

const file = (path: string, size: number, lfs = size > 10 * MB): ModelFile => ({
  path,
  size: Math.round(size),
  lfs,
});

const configs = (): ModelFile[] => [
  file('.gitattributes', 1519),
  file('LICENSE', 11_357),
  file('README.md', 18_240),
  file('config.json', 728),
  file('generation_config.json', 239),
  file('merges.txt', 1_671_853),
  file('tokenizer.json', 11_421_896),
  file('tokenizer_config.json', 9706),
  file('vocab.json', 2_776_833),
];

function shards(total: number, each: number, prefix = 'model'): ModelFile[] {
  const pad = (n: number) => String(n).padStart(5, '0');
  return Array.from({ length: total }, (_, i) =>
    file(`${prefix}-${pad(i + 1)}-of-${pad(total)}.safetensors`, i === total - 1 ? each * 0.37 : each),
  );
}

const quants: [string, number][] = [
  ['IQ2_M', 2.95],
  ['Q2_K', 3.18],
  ['Q3_K_S', 3.66],
  ['Q3_K_M', 4.02],
  ['Q3_K_L', 4.32],
  ['IQ4_XS', 4.48],
  ['Q4_K_S', 4.69],
  ['Q4_K_M', 4.92],
  ['Q5_K_S', 5.6],
  ['Q5_K_M', 5.73],
  ['Q6_K', 6.6],
  ['Q8_0', 8.54],
];

const ggufFiles = (): ModelFile[] => [
  file('.gitattributes', 3890),
  file('README.md', 22_110),
  file('config.json', 31),
  file('imatrix.dat', 4.99 * MB),
  ...quants.map(([name, size]) => file(`Orion-8B-Instruct-${name}.gguf`, size * GB)),
  file('mmproj-Orion-8B-Instruct-f16.gguf', 877 * MB),
  file('mmproj-Orion-8B-Instruct-Q8_0.gguf', 468 * MB),
  ...[1, 2, 3].map((n) =>
    file(`f16/Orion-8B-Instruct-f16-0000${n}-of-00003.gguf`, n === 3 ? 2.1 * GB : 7 * GB),
  ),
];

const summary = (
  id: string,
  task: string | null,
  library: string | null,
  tags: string[],
  downloads: number,
  likes: number,
  minutes: number,
  extra: Partial<ModelSummary> = {},
): ModelSummary => ({
  kind: 'model',
  id,
  author: id.includes('/') ? id.split('/')[0]! : null,
  downloads,
  likes,
  last_modified: ago(minutes),
  pipeline_tag: task,
  library_name: library,
  tags,
  gated: false,
  private: false,
  ...extra,
});

// Invented names, so nobody takes mock figures for real ones.
export const models: ModelSummary[] = [
  summary('northwind/Aurora-30B-Instruct', 'text-generation', 'transformers', ['safetensors', 'conversational', 'license:apache-2.0'], 2_413_882, 3921, 190),
  summary('quantfield/Orion-8B-Instruct-GGUF', 'image-text-to-text', 'gguf', ['gguf', 'imatrix', 'license:mit'], 884_210, 1204, 1500),
  summary('meridian-ai/Solstice-70B', 'text-generation', 'transformers', ['safetensors', 'license:other'], 1_220_034, 8811, 8000, { gated: true }),
  summary('lumen-labs/lumen-diffusion-xl', 'text-to-image', 'diffusers', ['diffusers', 'safetensors', 'license:openrail++'], 3_901_223, 6120, 60_000),
  summary('openvoice/whisper-grande-v3', 'automatic-speech-recognition', 'transformers', ['safetensors', 'pytorch', 'license:apache-2.0'], 5_412_908, 4410, 120_000),
  summary('cartograph/embed-multilingual-base', 'feature-extraction', 'sentence-transformers', ['safetensors', 'onnx', 'license:mit'], 9_800_121, 911, 240_000),
  summary('halden/Kestrel-Coder-14B-Instruct-2611-with-a-very-long-model-name-for-layout-tests', 'text-generation', 'transformers', ['safetensors', 'license:apache-2.0'], 41_220, 312, 35),
  summary('tessera/any2any-omni-7b', 'any-to-any', 'transformers', ['safetensors', 'license:cc-by-nc-4.0'], 120_443, 1809, 4200),
  summary('brightwater/tts-tidal-1', 'text-to-speech', 'transformers', ['safetensors', 'license:apache-2.0'], 302_880, 722, 9800),
  summary('opticon/segment-atlas-huge', 'mask-generation', 'transformers', ['safetensors', 'pytorch', 'license:apache-2.0'], 780_552, 530, 400_000),
  summary('vela/video-drift-1.3b', 'text-to-video', 'diffusers', ['diffusers', 'safetensors', 'license:mit'], 92_101, 1544, 2800),
  summary('fjord/rerank-fjord-m', 'text-ranking', 'sentence-transformers', ['safetensors', 'onnx', 'license:apache-2.0'], 1_910_774, 288, 88_000),
  summary('archive/legacy-lm', null, null, ['pytorch'], 1200, 4, 900_000),
  summary('polaris/Polaris-2B-mlx-4bit', 'text-generation', 'mlx', ['mlx', 'safetensors', 'license:gemma'], 18_020, 96, 700, { gated: true }),
];

for (let i = 1; i <= 34; i += 1) {
  models.push(
    summary(`community-${(i % 5) + 1}/finetune-${String(i).padStart(2, '0')}-8b`, 'text-generation', i % 2 ? 'transformers' : 'gguf', [i % 2 ? 'safetensors' : 'gguf', 'license:apache-2.0'], 90_000 - i * 2400, 400 - i * 9, 1000 * i),
  );
}

const data = (id: string, tags: string[], downloads: number, likes: number, minutes: number, extra: Partial<ModelSummary> = {}): ModelSummary =>
  summary(id, null, null, tags, downloads, likes, minutes, { kind: 'dataset', ...extra });

const tags = (format: string, size: string, tasks: string[], license = 'mit'): string[] => [
  ...tasks.map((task) => `task_categories:${task}`),
  `format:${format}`,
  `size_categories:${size}`,
  `license:${license}`,
  'region:us',
];

export const MANY_FILES = 'marketlab/ticks-by-day';

export const datasets: ModelSummary[] = [
  data(MANY_FILES, tags('parquet', '10M<n<100M', ['time-series-forecasting', 'tabular-regression']), 48_210, 62, 190),
  data('northwind/instruct-mix-2', tags('parquet', '1M<n<10M', ['text-generation', 'question-answering'], 'apache-2.0'), 912_440, 2210, 3100),
  // The same id as a model: the two must never be mixed up.
  data('northwind/Aurora-30B-Instruct', tags('json', '10K<n<100K', ['text-generation'], 'apache-2.0'), 12_004, 88, 5200),
  data('quiz-mini', tags('parquet', '100K<n<1M', ['question-answering'], 'cc-by-4.0'), 5_410_220, 1420, 420_000),
  data('meridian-ai/solstice-prompts', tags('json', 'n<1K', ['text-generation'], 'other'), 8110, 301, 900, { gated: true }),
  data('opticon/street-objects', tags('webdataset', '1M<n<10M', ['object-detection', 'image-segmentation'], 'cc-by-nc-4.0'), 77_300, 640, 12_000),
  data('openvoice/radio-hours', tags('audiofolder', '100K<n<1M', ['automatic-speech-recognition']), 33_812, 190, 60_000),
  data('cartograph/parallel-corpus', tags('csv', '10M<n<100M', ['translation']), 140_900, 515, 88_000),
  data('halden/code-review-comments-with-a-very-long-dataset-name-for-layout-tests', tags('json', '1M<n<10M', ['text-generation'], 'apache-2.0'), 9022, 41, 70),
  data('archive/old-letters', [], 310, 2, 900_000),
];

for (let i = 1; i <= 24; i += 1) {
  datasets.push(data(`community-${(i % 5) + 1}/survey-${String(i).padStart(2, '0')}`, tags(i % 2 ? 'csv' : 'parquet', '1K<n<10K', ['text-classification']), 9000 - i * 240, 90 - i * 3, 1400 * i));
}

/** What the Hub tells about some publishers. The others are organizations without more details. */
export const authors: Record<string, { fullname: string | null; kind: 'org' | 'user'; num_followers: number | null; verified?: boolean; pro?: boolean }> = {
  northwind: { fullname: 'Northwind Research', kind: 'org', num_followers: 124_125, verified: true },
  quantfield: { fullname: 'Quantfield', kind: 'user', num_followers: 9_410, pro: true },
  'meridian-ai': { fullname: 'Meridian AI', kind: 'org', num_followers: 48_302, verified: true },
  'community-1': { fullname: 'Ines Okafor', kind: 'user', num_followers: 312 },
  'community-2': { fullname: null, kind: 'user', num_followers: 1 },
  marketlab: { fullname: 'Market Lab', kind: 'org', num_followers: null },
};

/** Trading days: 5040 of them, like `year=2007/date=2007-06-27/part-0.parquet`. */
function ticks(): ModelFile[] {
  const files = [file('.gitattributes', 2461), file('README.md', 13_752), file('manifest.csv', 783_039, false)];
  for (let i = 0; i < 5040; i += 1) {
    const year = 2007 + Math.floor(i / 252);
    const day = new Date(Date.UTC(year, 0, 2 + Math.floor((i % 252) * 1.44))).toISOString().slice(0, 10);
    files.push(file(`year=${year}/date=${day}/part-0.parquet`, 300_000 + ((i * 7919) % 90_000), true));
  }
  return files;
}

function dataFiles(id: string): ModelFile[] {
  if (id === MANY_FILES) return ticks();
  if (id === 'northwind/instruct-mix-2') {
    const part = (name: string, n: number, size: number) =>
      Array.from({ length: n }, (_, i) => file(`data/${name}-${String(i).padStart(5, '0')}-of-${String(n).padStart(5, '0')}.parquet`, size));
    return [file('.gitattributes', 2310), file('README.md', 9411), file('LICENSE', 11_357), ...part('train', 12, 243 * MB), ...part('validation', 1, 61 * MB), ...part('test', 2, 48 * MB), file('raw/export.jsonl.gz', 1.9 * GB), file('raw/export.csv', 2.2 * GB)];
  }
  if (id === 'opticon/street-objects') {
    return [file('README.md', 4021), file('labels.json', 24 * MB), ...Array.from({ length: 24 }, (_, i) => file(`shards/street-${String(i).padStart(6, '0')}.tar`, 1.02 * GB)), file('preview/one.jpg', 210_331), file('preview/drive.mp4', 8.1 * MB)];
  }
  return [file('.gitattributes', 2310), file('README.md', 5120), file('train.jsonl', 88 * MB), file('test.jsonl', 9 * MB), file('dataset_infos.json', 1204)];
}

export const sha = (seed: string): string => {
  let h = 0x811c9dc5;
  let out = '';
  for (const char of seed) h = Math.imul(h ^ char.charCodeAt(0), 0x01000193) >>> 0;
  for (let i = 0; i < 40; i += 1) {
    h = Math.imul(h ^ (h >>> 13) ^ i, 0x01000193) >>> 0;
    out += ((h >>> 9) & 15).toString(16);
  }
  return out;
};

function filesFor(model: ModelSummary): ModelFile[] {
  if (model.id === 'quantfield/Orion-8B-Instruct-GGUF') return ggufFiles();
  if (model.library_name === 'gguf') {
    const name = model.id.split('/')[1]!;
    return [file('README.md', 3000), ...quants.slice(1, 8).map(([q, s]) => file(`${name}.${q}.gguf`, s * GB))];
  }
  if (model.library_name === 'diffusers') {
    return [
      file('.gitattributes', 1519),
      file('README.md', 9120),
      file('model_index.json', 609),
      file('scheduler/scheduler_config.json', 479),
      file('text_encoder/config.json', 565),
      file('text_encoder/model.safetensors', 492 * MB),
      file('text_encoder/model.onnx', 493 * MB),
      file('tokenizer/merges.txt', 524_619),
      file('tokenizer/tokenizer_config.json', 737),
      file('tokenizer/vocab.json', 1_059_962),
      file('unet/config.json', 1680),
      file('unet/diffusion_pytorch_model.safetensors', 10.27 * GB),
      file('unet/diffusion_pytorch_model.fp16.safetensors', 5.14 * GB),
      file('vae/config.json', 642),
      file('vae/diffusion_pytorch_model.safetensors', 335 * MB),
      file('vae/diffusion_pytorch_model.bin', 335 * MB),
    ];
  }
  if (model.id === 'archive/legacy-lm') {
    return [file('README.md', 900), file('config.json', 570), file('pytorch_model.bin', 1.2 * GB), file('vocab.txt', 231_508)];
  }
  const big = /70B|30B/.test(model.id);
  return [
    ...configs(),
    ...shards(big ? 17 : 4, 4.97 * GB),
    file('model.safetensors.index.json', 98_000),
    file('original/consolidated.00.pth', big ? 64 * GB : 14 * GB),
    file('original/params.json', 211),
  ];
}

const seed = (kind: RepoKind, id: string) => (kind === 'dataset' ? `datasets/${id}` : id);

export function detail(model: ModelSummary, revision: string): ModelDetail {
  const files = model.kind === 'dataset' ? dataFiles(model.id) : filesFor(model);
  return {
    ...model,
    commit: sha(seed(model.kind, model.id) + revision),
    revision,
    license: model.tags.find((tag) => tag.startsWith('license:'))?.slice(8) ?? null,
    total_size: files.reduce((sum, item) => sum + item.size, 0),
    files,
  };
}

export interface MockJob extends Job {
  files: JobFile[];
}

let counter = 0;
export function makeJob(
  model: ModelSummary,
  files: ModelFile[],
  patch: Partial<MockJob> & { progress?: number } = {},
): MockJob {
  counter += 1;
  const { progress = 0, ...rest } = patch;
  const total = files.reduce((sum, item) => sum + item.size, 0);
  let left = Math.round(total * progress);
  const jobFiles: JobFile[] = [...files]
    .sort((a, b) => a.size - b.size)
    .map((item) => {
      const done = Math.min(item.size, left);
      left -= done;
      return {
        path: item.path,
        size: item.size,
        done_bytes: done,
        state: done === item.size ? 'done' : 'pending',
        error: null,
      };
    });
  return {
    id: `job-${counter}`,
    kind: model.kind,
    model_id: model.id,
    revision: 'main',
    commit: sha(`${seed(model.kind, model.id)}main`),
    root: '/mnt/models',
    destination: `/mnt/models/${seed(model.kind, model.id)}`,
    state: 'queued',
    wait_reason: null,
    error: null,
    total_bytes: total,
    done_bytes: Math.round(total * progress),
    speed_bps: 0,
    eta_seconds: null,
    file_count: files.length,
    files_done: jobFiles.filter((item) => item.state === 'done').length,
    parquet_count: jobFiles.filter((item) => /\.(?:parquet|pq)$/i.test(item.path)).length,
    created_at: ago(60 - counter),
    started_at: null,
    finished_at: null,
    files: jobFiles,
    ...rest,
  };
}

/* ------------------------------------------------------------ Parquet */

type Column = PreviewColumn;
const column = (name: string, type: string, physical: string | null, logical: string | null, compression = 'SNAPPY', nullable = true): Column => ({
  name,
  type,
  physical,
  logical,
  nullable,
  compression,
  compressed_bytes: 0,
  uncompressed_bytes: 0,
  null_count: 0,
});

function random(seed: number): () => number {
  let a = seed >>> 0;
  return () => {
    a = (a + 0x6d2b79f5) >>> 0;
    let t = a;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const hash = (text: string): number => {
  let h = 0x811c9dc5;
  for (const char of text) h = Math.imul(h ^ char.charCodeAt(0), 0x01000193) >>> 0;
  return h;
};

const WORDS = 'the a sun ray river stone light north quiet model answer question data table value step check result simple clear short long small large first next river field summer winter garden letter number column row page file read write'.split(' ');
const pick = <T>(r: () => number, list: readonly T[]): T => list[Math.floor(r() * list.length)]!;
function sentence(r: () => number, words: number): string {
  const out = Array.from({ length: words }, () => pick(r, WORDS));
  out[0] = out[0]!.charAt(0).toUpperCase() + out[0]!.slice(1);
  return `${out.join(' ')}.`;
}
function paragraph(r: () => number, sentences: number): string {
  return Array.from({ length: sentences }, () => sentence(r, 6 + Math.floor(r() * 12))).join(r() < 0.2 ? '\n\n' : ' ');
}

const TEXT_CAP = 2000;
const LIST_CAP = 100;
const text = (value: string): Cell => (value.length > TEXT_CAP ? { $text: value.slice(0, TEXT_CAP), length: value.length } : value);

interface Schema {
  columns: Column[];
  rows: number;
  groups: number;
  createdBy: string;
  /** Rows that fit in the 2 MiB budget of one answer. */
  budget: number;
  row: (r: () => number, i: number) => Cell[];
}

function instructSchema(path: string): Schema {
  const split = /validation/.test(path) ? 5000 : /test/.test(path) ? 2500 : 41_217 + (hash(path) % 900);
  const sources = ['forum', 'docs', 'chat', 'books', 'code-review', 'wiki'];
  return {
    rows: split,
    groups: Math.ceil(split / 10_000),
    createdBy: 'parquet-cpp-arrow version 14.0.1',
    budget: 120,
    columns: [
      column('id', 'int64', 'INT64', null, 'ZSTD', false),
      column('prompt', 'string', 'BYTE_ARRAY', 'String'),
      column('response', 'string', 'BYTE_ARRAY', 'String', 'ZSTD'),
      column('source', 'string', 'BYTE_ARRAY', 'String'),
      column('score', 'double', 'DOUBLE', null),
      column('turns', 'int32', 'INT32', null),
      column('is_safe', 'bool', 'BOOLEAN', null),
      column('created_at', 'timestamp[us, UTC]', 'INT64', 'Timestamp(isAdjustedToUTC=true, timeUnit=microseconds)'),
      column('tags', 'list<string>', null, null),
      column('meta', 'struct<lang: string, tokens: int32, model: string>', null, null),
      column('image', 'binary', 'BYTE_ARRAY', null, 'UNCOMPRESSED'),
      column('embedding', 'list<float>', null, null, 'UNCOMPRESSED'),
      column('price', 'decimal(10, 2)', 'FIXED_LEN_BYTE_ARRAY', 'Decimal(precision=10, scale=2)'),
      column('day', 'date', 'INT32', 'Date'),
      column('user_id', 'uint64', 'INT64', 'Int(bitWidth=64, isSigned=false)'),
    ],
    row: (r, i) => {
      const long = r() < 0.12;
      const tags = Array.from({ length: Math.floor(r() * 4) }, () => pick(r, ['math', 'code', 'safety', 'casual', 'science', 'long-form']));
      const time = Date.UTC(2024, 0, 1) + Math.floor(r() * 300 * 86_400_000) + Math.floor(r() * 1e6);
      const score = r();
      const kind = r();
      return [
        1_000_000 + i,
        r() < 0.04 ? '' : sentence(r, 5 + Math.floor(r() * 14)).replace(/\.$/, '?'),
        text(long ? paragraph(r, 60 + Math.floor(r() * 80)) : paragraph(r, 1 + Math.floor(r() * 4))),
        pick(r, sources),
        score < 0.05 ? null : score < 0.08 ? 'NaN' : Math.round(score * 10_000) / 1000,
        1 + Math.floor(r() * 8),
        r() < 0.93,
        `${new Date(time).toISOString().slice(0, 23)}${String(Math.floor(r() * 1000)).padStart(3, '0')}Z`,
        // The server writes "…" where its budget ran out.
        i % 50 === 7 ? '…' : tags,
        { lang: pick(r, ['en', 'es', 'de', 'fr', 'ja']), tokens: 40 + Math.floor(r() * 3000), model: pick(r, ['writer-a', 'writer-b', null as never]) },
        kind < 0.3 ? null : { $bytes: 1200 + Math.floor(r() * 240_000), mime: kind < 0.75 ? 'image/png' : kind < 0.95 ? 'image/jpeg' : null },
        { $list: Array.from({ length: LIST_CAP }, () => Math.round((r() * 2 - 1) * 1e4) / 1e4), length: 768 },
        r() < 0.1 ? null : (r() * 9000).toFixed(2),
        new Date(time).toISOString().slice(0, 10),
        r() < 0.3 ? String(9_007_199_254_740_993n + BigInt(i)) : 40_000_000 + Math.floor(r() * 1e9),
      ];
    },
  };
}

function tickSchema(path: string): Schema {
  const rows = /date=2008-01-02\//.test(path) ? 0 : 2000 + (hash(path) % 6000);
  const day = /date=(\d{4}-\d{2}-\d{2})/.exec(path)?.[1] ?? '2007-01-02';
  const start = Date.parse(`${day}T14:30:00Z`);
  return {
    rows,
    groups: rows ? 1 : 0,
    createdBy: 'polars-1.9.0',
    budget: 200,
    columns: [
      column('ts', 'timestamp[ns]', 'INT64', 'Timestamp(isAdjustedToUTC=false, timeUnit=nanoseconds)', 'LZ4', false),
      column('symbol', 'string', 'BYTE_ARRAY', 'String', 'LZ4', false),
      column('bid', 'double', 'DOUBLE', null, 'LZ4'),
      column('ask', 'double', 'DOUBLE', null, 'LZ4'),
      column('bid_size', 'int32', 'INT32', null, 'LZ4'),
      column('ask_size', 'int32', 'INT32', null, 'LZ4'),
      column('venue', 'string', 'BYTE_ARRAY', 'String', 'LZ4'),
      column('halted', 'bool', 'BOOLEAN', null, 'LZ4'),
      column('conditions', 'list<string>', null, null, 'LZ4'),
    ],
    row: (r, i) => {
      const mid = 40 + (hash(day) % 400) / 3 + Math.sin(i / 50) * 2;
      return [
        new Date(start + i * 2300 + Math.floor(r() * 2000)).toISOString().replace('Z', `${String(Math.floor(r() * 1e6)).padStart(6, '0')}`),
        pick(r, ['AURA', 'BRKW', 'CRTG', 'FJRD']),
        Math.round((mid - r() * 0.04) * 100) / 100,
        r() < 0.01 ? null : Math.round((mid + r() * 0.04) * 100) / 100,
        100 * (1 + Math.floor(r() * 40)),
        100 * (1 + Math.floor(r() * 40)),
        pick(r, ['XNYS', 'XNAS', 'ARCX', 'BATS']),
        r() < 0.002,
        r() < 0.7 ? [] : [pick(r, ['@', 'F', 'T', 'I'])],
      ];
    },
  };
}

/** 2,000 columns, some with names that objects already have. */
function wideSchema(): Schema {
  const names = ['constructor', '__proto__', 'toString', 'hasOwnProperty'];
  return {
    rows: 500,
    groups: 1,
    createdBy: 'parquet-cpp-arrow version 16.1.0',
    budget: 200,
    columns: [
      column(names[0]!, 'string', 'BYTE_ARRAY', 'String', 'ZSTD'),
      column(names[1]!, 'int64', 'INT64', null, 'ZSTD'),
      column(names[2]!, 'bool', 'BOOLEAN', null, 'ZSTD'),
      column(names[3]!, 'double', 'DOUBLE', null, 'ZSTD'),
      ...Array.from({ length: 1996 }, (_, i) => column(`f${String(i + 4).padStart(4, '0')}`, 'float', 'FLOAT', null, 'ZSTD')),
    ],
    row: (r, i) => [
      `sample-${i}`,
      i * 7,
      r() < 0.5,
      Math.round(r() * 1e4) / 100,
      ...Array.from({ length: 1996 }, () => Math.round(r() * 1000) / 1000),
    ],
  };
}

/** One page of a Parquet file. Null when the file is not Parquet that a reader understands. */
export function parquetPreview(id: string, path: string, size: number, offset: number, limit: number): Preview | null {
  if (/legacy|broken/.test(path) || !/\.(?:parquet|pq)$/i.test(path)) return null;
  const schema = id === MANY_FILES ? tickSchema(path) : /^wide\//.test(path) ? wideSchema() : instructSchema(path);
  const seed = hash(path);
  const end = Math.min(schema.rows, offset + Math.min(limit, schema.budget));
  const rows: Cell[][] = [];
  for (let i = offset; i < end; i += 1) rows.push(schema.row(random(seed ^ Math.imul(i + 1, 2654435761)), i));
  const r = random(seed);
  const weights = schema.columns.map((one) => (/string|list|binary/.test(one.type) ? 6 : 1) * (0.5 + r()));
  const sum = weights.reduce((a, b) => a + b, 0);
  const columns = schema.columns.map((one, i) => {
    const disk = Math.round((size * weights[i]!) / sum);
    const nested = one.physical === null;
    return {
      ...one,
      compressed_bytes: disk,
      uncompressed_bytes: one.compression === 'UNCOMPRESSED' ? disk : Math.round(disk * (1.4 + r() * 3)),
      null_count: !one.nullable ? 0 : nested && r() < 0.5 ? null : Math.floor(schema.rows * r() * 0.08),
    };
  });
  return {
    path,
    size,
    num_rows: schema.rows,
    row_groups: schema.groups,
    created_by: schema.createdBy,
    columns,
    offset,
    rows,
    truncated: end < Math.min(schema.rows, offset + limit),
  };
}
