import type { ModelFile } from './api/types';

export type FileKind =
  | 'safetensors'
  | 'gguf'
  | 'projector'
  | 'weights'
  | 'config'
  | 'tokenizer'
  | 'support'
  | 'other';

const baseName = (path: string): string => path.slice(path.lastIndexOf('/') + 1);

const GGUF = /\.gguf(?:[-.]?split-[a-z]+|[-.]part-?\d+(?:of-?\d+)?)?$/i;
const OTHER_WEIGHTS =
  /\.(?:bin|pt|pth|ckpt|onnx|onnx_data|onnx\.data|pb|h5|hdf5|msgpack|ot|tflite|mlmodel|mlpackage|nemo|keras|npz|pkl|pickle|llamafile|engine|dat)$/i;
// Index files such as pytorch_model.bin.index.json belong to their weights.
const OTHER_INDEX = /\.(?:bin|pt|pth|h5|msgpack)\.index(?:\.[\w-]+)?\.json$/i;
const TOKENIZER =
  /(?:^tokenizer|^vocab|^merges\.txt$|^special_tokens_map|^added_tokens|tokens?\.json$|\.tiktoken$|^spiece|^sentencepiece|\.spm$|\.bpe$|^chat_template|^tekken|\.model$)/i;
const SUPPORT = /(?:^(?:readme|license|licence|notice|usage_policy|use_policy|copying))|\.(?:py|jinja2?|md|rst|yaml|yml|toml|cfg|ini)$/i;

/** Calibration data is never larger than this, even for very large models. */
const IMATRIX_MAX = 300_000_000;

/**
 * Data that was used to make a quantization. Models made with it often have `imatrix` in their name
 * too, so the word alone is not enough: it must be first or last, or the file must be small.
 */
function isImatrix(name: string, size: number | undefined): boolean {
  if (!/imatrix/i.test(name)) return false;
  const stem = name.replace(GGUF, '');
  if (/^imatrix/i.test(stem)) return true;
  const quantized = quantLabel(stem) !== null;
  if (/imatrix$/i.test(stem)) return !quantized || (size ?? 0) <= IMATRIX_MAX;
  return !quantized && size !== undefined && size <= IMATRIX_MAX;
}

/** Give the size when it is known: a GGUF file with `imatrix` inside its name needs it. */
export function fileKind(path: string, size?: number): FileKind {
  const name = baseName(path);
  if (GGUF.test(name)) return /(?:^|[-_.])mmproj/i.test(name) ? 'projector' : isImatrix(name, size) ? 'other' : 'gguf';
  if (/\.safetensors$/i.test(name)) return 'safetensors';
  if (OTHER_INDEX.test(name)) return 'weights';
  if (/imatrix/i.test(name) && /\.dat$/i.test(name)) return 'other';
  if (OTHER_WEIGHTS.test(name)) return 'weights';
  if (name.startsWith('.')) return 'other';
  if (TOKENIZER.test(name)) return 'tokenizer';
  if (/\.json$/i.test(name)) return 'config';
  if (SUPPORT.test(name)) return 'support';
  return 'other';
}

/** Small files that a model needs beside its weights: config, tokenizer, code, license. */
export function isCompanion(path: string): boolean {
  const kind = fileKind(path);
  return kind === 'config' || kind === 'tokenizer' || kind === 'support';
}

/** Parts that work beside a model but are no model: never a start choice. */
const HELPER =
  /(?:^|[-_./])(?:mmproj|drafts?|drafter|dflash\d*|dspark\d*|eagle\d*|medusa|speculators?|loras?|adapters?|vae|clip[-_]?[lg]|clip[-_]?vision|t5-?xxl|text[-_]?encoders?|vocoder|vocab|codec|tokenizer|text[-_]normalizer|engram|refusal[-_]directions?|control[-_]?vectors?|cvec|patch(?:es)?|upscalers?)(?=$|[-_./])/i;
/** `mtp/x.gguf` and `mtp-x.gguf` are helpers. `x-MTP.gguf` can be a whole model, so its size decides. */
const MTP_FIRST = /(?:^|\/)mtp(?=$|[-_./])/i;
const MTP_INSIDE = /mtp/i;

const isHelper = (path: string): boolean => {
  const stem = path.replace(/\.[^./]+$/, '');
  return HELPER.test(stem) || MTP_FIRST.test(stem);
};

export interface QuantSet {
  key: string;
  /** Shown to the user: the quantization, or the file name when two sets have the same one. */
  label: string;
  /** The quantization, never replaced by a name. Null when the name does not say it. */
  quant: string | null;
  /** Base file name, shown when two sets share a label. */
  name: string;
  files: ModelFile[];
  size: number;
  /** Number of parts that the file names promise. */
  parts: number;
  complete: boolean;
  /** Draft model, LoRA, VAE, text encoder and so on. */
  helper: boolean;
}

const SHARD = /-(\d{3,6})-of-(\d{3,6})(?=\.gguf$)/i;
const SPLIT = /\.gguf(?:[-.]?split-([a-z]+)|[-.]part-?(\d+)(?:of-?(\d+))?)$/i;
const QUANT =
  /(?:^|[-_./])((?:UD-)?(?:I?Q|P?TQ|PQ)\d(?:_\d|_[A-Z]+\d*(?:_[A-Z]+\d*)*)*(?:_\d+)*(?:-?imat)?|BF16|F16|F32|FP16|FP32|F64|MXFP4(?:_MOE)?|NVFP4)(?=$|[-_./])/gi;
const BITS_PER_WEIGHT = /(?:^|[-_])(\d+\.\d+bpw)(?=$|[-_.])/i;
/** Some video models are two files that only work together, one for each half of the work. */
const NOISE = /(high|low)(?=[-_]?noise)/gi;

function quantLabel(stem: string): string | null {
  let found: string | null = null;
  // Adjacent matches share a separator, so step back one character each time.
  QUANT.lastIndex = 0;
  for (let match = QUANT.exec(stem); match; match = QUANT.exec(stem)) {
    found = match[1] ?? null;
    QUANT.lastIndex = match.index + Math.max(1, match[0].length - 1);
  }
  found ??= BITS_PER_WEIGHT.exec(stem)?.[1] ?? null;
  return found ? found.toUpperCase() : null;
}

interface Group {
  stem: string;
  files: ModelFile[];
  parts: number;
}

/** Joins the high noise and the low noise file of the same quantization. */
function joinNoisePairs(groups: Group[]): Group[] {
  const kinds = new Set(groups.flatMap((group) => (group.stem.match(NOISE) ?? []).map((word) => word.toLowerCase())));
  if (kinds.size < 2) return groups;
  const joined = new Map<string, Group[]>();
  for (const group of groups) {
    const stem = group.stem.replace(NOISE, '');
    joined.set(stem, [...(joined.get(stem) ?? []), group]);
  }
  return [...joined].map(([stem, halves]) => ({
    stem,
    files: halves.flatMap((half) => half.files),
    // A half that is not there is a missing part.
    parts: halves.reduce((sum, half) => sum + half.parts, 0) + (halves.length < 2 && stem !== halves[0]!.stem ? 1 : 0),
  }));
}

/** Groups GGUF files by quantization; split files become one set. Smallest first. */
export function quantSets(files: ModelFile[]): QuantSet[] {
  const byStem = new Map<string, Group>();
  for (const file of files) {
    if (fileKind(file.path, file.size) !== 'gguf') continue;
    const shard = SHARD.exec(file.path);
    const split = SPLIT.exec(file.path);
    const stem = file.path.replace(SHARD, '').replace(SPLIT, '').replace(/\.gguf$/i, '');
    const promised = shard ? Number(shard[2]) : split?.[3] ? Number(split[3]) : 0;
    const group = byStem.get(stem) ?? { stem, files: [], parts: 0 };
    group.files.push(file);
    group.parts = Math.max(group.parts, promised, group.files.length);
    byStem.set(stem, group);
  }

  const sets = joinNoisePairs([...byStem.values()]).map((group): QuantSet => {
    const name = baseName(group.stem);
    const quant = quantLabel(name) ?? quantLabel(group.stem);
    return {
      key: group.stem,
      label: quant ?? name,
      quant,
      name,
      files: group.files,
      size: group.files.reduce((sum, file) => sum + file.size, 0),
      parts: group.parts,
      complete: group.files.length === group.parts,
      helper: group.files.some((file) => isHelper(file.path)),
    };
  });

  const sizes = sets.filter((set) => !set.helper).map((set) => set.size).sort((a, b) => a - b);
  const usual = sizes[Math.floor(sizes.length / 2)] ?? 0;
  for (const set of sets) if (MTP_INSIDE.test(set.name) && set.size < usual / 4) set.helper = true;

  // Models and helpers are not shown together, so only sets of the same kind can be mixed up.
  for (const helper of [false, true]) {
    const same = sets.filter((set) => set.helper === helper);
    const seen = new Map<string, number>();
    for (const set of same) seen.set(set.label, (seen.get(set.label) ?? 0) + 1);
    for (const set of same) if ((seen.get(set.label) ?? 0) > 1) set.label = set.name;
  }
  return sets.sort((a, b) => a.size - b.size || a.label.localeCompare(b.label));
}

/** Vision models need one projector beside the weights. F16 is the usual choice. */
export function pickProjector(files: ModelFile[]): ModelFile | null {
  const all = files.filter((file) => fileKind(file.path, file.size) === 'projector');
  return (
    all.find((file) => /(?:^|[-_.])f16(?=[-_.])/i.test(file.path)) ??
    all.sort((a, b) => a.size - b.size)[0] ??
    null
  );
}

export interface Preset {
  id: string;
  /** `format` and `split` are for datasets: see `datasets.ts`. */
  kind: 'all' | 'safetensors' | 'gguf' | 'format' | 'split';
  paths: Set<string>;
  size: number;
  quant?: QuantSet;
  /** The format or part of a dataset. */
  label?: string;
  /** The start choice. At most one preset has it. */
  recommended?: boolean;
}

const sumSize = (files: ModelFile[]): number => files.reduce((sum, file) => sum + file.size, 0);

export function preset(id: string, kind: Preset['kind'], files: ModelFile[], quant?: QuantSet): Preset {
  return { id, kind, quant, paths: new Set(files.map((file) => file.path)), size: sumSize(files) };
}

/* ------------------------------------------------------- start choice */

const quantBits = (quant: string): number => Number(/\d+/.exec(quant)?.[0] ?? 0);

/** The usual quality first: about 4 bits, then a little more, then less. Lower is better. */
function quantRank(quant: string | null): number {
  if (!quant) return 1000;
  const name = quant.replace(/^UD-/, '');
  const ud = quant === name ? 0 : 0.5;
  const bits = quantBits(name);
  const byBits = [4, 5, 6, 3, 8, 2, 1, 16, 32].indexOf(bits);
  const kinds = [/^Q\d_K_M$/, /^Q\d_K$/, /^Q\d_K_[LP]$/, /^Q\d_K_XL$/, /^Q\d_K_S$/, /^Q\d_[01]$/, /^IQ\d_[A-Z]+$/];
  const kind = kinds.findIndex((pattern) => pattern.test(name));
  return (byBits < 0 ? 50 : byBits) * 10 + (kind < 0 ? kinds.length : kind) + ud;
}

/** The name of the model in a file name: without quantization, its method, the size and `mtp`. */
function modelName(set: QuantSet): string {
  let name = `-${set.name.toLowerCase()}-`;
  if (set.quant) name = name.replace(new RegExp(`[-_.]${set.quant.toLowerCase().replace('.', '\\.')}(?=[-_.])`), '');
  return name.replace(/[-_.](?:\d+\.\d+bpw|\d+(?:\.\d+)?gb|mtp|i1|ud|dw|ad|gsq|rco)(?=[-_.])/g, '').replace(/[-_.]+$/, '');
}

/**
 * The one set to start with. Null when the repository holds different models and none of them is
 * clearly the main one.
 */
function mainQuant(sets: QuantSet[]): QuantSet | null {
  const usable = sets.filter((set) => !set.helper && set.complete);
  // `x-fast` is a variant of `x`. Every variant counts for the model with the shortest name.
  const names = [...new Set(usable.map(modelName))].sort((a, b) => a.length - b.length);
  const rootOf = (name: string) => names.find((other) => name === other || /^[-_.]/.test(name.startsWith(other) ? name.slice(other.length) : ''))!;
  const counts = new Map<string, number>();
  for (const set of usable) {
    const root = rootOf(modelName(set));
    counts.set(root, (counts.get(root) ?? 0) + 1);
  }
  const root = [...counts].find(([, count]) => count * 3 >= usable.length * 2)?.[0];
  if (root === undefined) return null;
  const own = usable.filter((set) => modelName(set) === root);
  // A patch can have the same name as the model. Its size does not fit its bits.
  const weight = (set: QuantSet) => (set.quant ? set.size / Math.max(2, quantBits(set.quant)) : Infinity);
  const heaviest = Math.max(0, ...own.map(weight).filter(Number.isFinite));
  const [best, next] = own
    .filter((set) => weight(set) >= heaviest / 4)
    .sort((a, b) => quantRank(a.quant) - quantRank(b.quant) || a.key.length - b.key.length || a.size - b.size);
  return best && (best.quant || !next) ? best : null;
}

/** Size of the largest other model file. Its parts count together. */
function largestOther(files: ModelFile[]): number {
  const sizes = new Map<string, number>();
  for (const file of files) {
    if (fileKind(file.path, file.size) !== 'weights') continue;
    const key = file.path.replace(/-?\d{3,6}-of-\d{3,6}/, '').replace(/([._-])\d{2}(?=\.[a-z]+$)/, '$1');
    sizes.set(key, (sizes.get(key) ?? 0) + file.size);
  }
  return Math.max(0, ...sizes.values());
}

/** Are the safetensors the model itself, and not a small part beside other weights? */
function safetensorsAreMain(files: ModelFile[], safetensors: ModelFile[], sets: QuantSet[]): boolean {
  if (!sets.length) return sumSize(safetensors) * 2 >= largestOther(files);
  const own = sumSize(safetensors.filter((file) => !isHelper(file.path)));
  return own > 0 && own * 2 >= sets.reduce((sum, set) => sum + set.size, 0);
}

export function buildPresets(files: ModelFile[]): Preset[] {
  const all = preset('all', 'all', files);
  const presets = [all];
  const companions = files.filter((file) => isCompanion(file.path));
  const safetensors = files.filter((file) => fileKind(file.path) === 'safetensors');
  const sets = quantSets(files);
  let start: Preset | undefined;
  if (safetensors.length) {
    const only = preset('safetensors', 'safetensors', [...safetensors, ...companions]);
    presets.push(only);
    if (safetensorsAreMain(files, safetensors, sets)) start = only;
  }
  const main = mainQuant(sets);
  const projector = pickProjector(files);
  const extra = projector ? [projector] : [];
  // Helpers are no choice of their own beside a model. They stay in the file list.
  const models = sets.filter((set) => !set.helper);
  for (const quant of models.length ? models : sets) {
    const one = preset(`gguf:${quant.key}`, 'gguf', [...quant.files, ...companions, ...extra], quant);
    presets.push(one);
    if (quant === main) start ??= one;
  }
  // Without GGUF files the whole repository is the model.
  if (!sets.length && !files.some((file) => fileKind(file.path, file.size) === 'projector')) start ??= all;
  if (start && files.length) start.recommended = true;
  return presets;
}

/** The most useful start. Undefined when nothing clearly fits: then the user chooses. */
export function defaultPreset(presets: Preset[]): Preset | undefined {
  return presets.find((preset) => preset.recommended);
}

export function samePaths(a: ReadonlySet<string>, b: ReadonlySet<string>): boolean {
  if (a.size !== b.size) return false;
  for (const item of a) if (!b.has(item)) return false;
  return true;
}

/* ------------------------------------------------------------------ tree */

export interface TreeFile {
  type: 'file';
  name: string;
  path: string;
  size: number;
  file: ModelFile;
}
export interface TreeFolder {
  type: 'folder';
  name: string;
  path: string;
  size: number;
  files: ModelFile[];
  children: TreeNode[];
}
export type TreeNode = TreeFile | TreeFolder;

export type FileSort = 'name' | 'size';

/** One collator for all: making one for every comparison is slow with thousands of files. */
export const byPath = new Intl.Collator('en', { numeric: true });

/** With `compact`, a folder that holds only one thing is one row with it: `date=2007-06-27/part-0.parquet`. */
export function buildTree(files: ModelFile[], sort: FileSort, descending: boolean, compact = false): TreeFolder {
  const root: TreeFolder = { type: 'folder', name: '', path: '', size: 0, files: [], children: [] };
  const folders = new Map<string, TreeFolder>([['', root]]);
  for (const file of files) {
    const parts = file.path.split('/');
    let current = root;
    root.files.push(file);
    root.size += file.size;
    let path = '';
    for (let i = 0; i < parts.length - 1; i += 1) {
      path = i ? `${path}/${parts[i]}` : parts[i]!;
      let folder = folders.get(path);
      if (!folder) {
        folder = { type: 'folder', name: parts[i]!, path, size: 0, files: [], children: [] };
        folders.set(path, folder);
        current.children.push(folder);
      }
      folder.files.push(file);
      folder.size += file.size;
      current = folder;
    }
    current.children.push({ type: 'file', name: parts.at(-1)!, path: file.path, size: file.size, file });
  }
  const direction = descending ? -1 : 1;
  // The deepest folders first, so that a joined row takes finished children.
  for (const folder of [...folders.values()].reverse()) {
    if (compact) folder.children = folder.children.map(joinLonely);
    folder.children.sort((a, b) => {
      if (a.type !== b.type) return a.type === 'folder' ? -1 : 1;
      const byName = byPath.compare(a.name, b.name);
      return direction * (sort === 'size' ? a.size - b.size || byName : byName);
    });
  }
  return root;
}

function joinLonely(node: TreeNode): TreeNode {
  const [only, more] = node.type === 'folder' ? node.children : [];
  return only && !more ? { ...only, name: `${node.name}/${only.name}` } : node;
}

/** How many files of each folder are chosen, in one pass. */
export function countSelected(files: ModelFile[], selected: ReadonlySet<string>): Map<string, number> {
  const counts = new Map<string, number>();
  for (const { path } of files) {
    if (!selected.has(path)) continue;
    for (let at = path.indexOf('/'); at >= 0; at = path.indexOf('/', at + 1)) {
      const folder = path.slice(0, at);
      counts.set(folder, (counts.get(folder) ?? 0) + 1);
    }
    counts.set('', (counts.get('') ?? 0) + 1);
  }
  return counts;
}

export function visibleRows(
  root: TreeFolder,
  isOpen: (path: string) => boolean,
): { node: TreeNode; depth: number }[] {
  const rows: { node: TreeNode; depth: number }[] = [];
  const walk = (folder: TreeFolder, depth: number) => {
    for (const node of folder.children) {
      rows.push({ node, depth });
      if (node.type === 'folder' && isOpen(node.path)) walk(node, depth + 1);
    }
  };
  walk(root, 0);
  return rows;
}
