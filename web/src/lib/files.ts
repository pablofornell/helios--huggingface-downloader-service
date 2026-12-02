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

export function fileKind(path: string): FileKind {
  const name = baseName(path);
  if (GGUF.test(name)) return /(?:^|[-_.])mmproj/i.test(name) ? 'projector' : /imatrix/i.test(name) ? 'other' : 'gguf';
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

export interface QuantSet {
  key: string;
  label: string;
  /** Base file name, shown when two sets share a label. */
  name: string;
  files: ModelFile[];
  size: number;
  /** Number of parts that the file names promise. */
  parts: number;
  complete: boolean;
}

const SHARD = /-(\d{3,5})-of-(\d{3,5})(?=\.gguf$)/i;
const SPLIT = /\.gguf(?:[-.]?split-([a-z]+)|[-.]part-?(\d+)(?:of-?(\d+))?)$/i;
const QUANT =
  /(?:^|[-_./])((?:UD-)?(?:I?Q|TQ)\d(?:_\d|_[A-Z]+\d*(?:_[A-Z]+\d*)*)*(?:_\d+)*(?:-?imat)?|BF16|F16|F32|FP16|FP32|F64|MXFP4(?:_MOE)?)(?=$|[-_./])/gi;

function quantLabel(stem: string): string | null {
  let found: string | null = null;
  // Adjacent matches share a separator, so step back one character each time.
  QUANT.lastIndex = 0;
  for (let match = QUANT.exec(stem); match; match = QUANT.exec(stem)) {
    found = match[1] ?? null;
    QUANT.lastIndex = match.index + Math.max(1, match[0].length - 1);
  }
  return found ? found.toUpperCase() : null;
}

/** Groups GGUF files by quantization; split files become one set. Smallest first. */
export function quantSets(files: ModelFile[]): QuantSet[] {
  const groups = new Map<string, { stem: string; files: ModelFile[]; parts: number }>();
  for (const file of files) {
    if (fileKind(file.path) !== 'gguf') continue;
    const shard = SHARD.exec(file.path);
    const split = SPLIT.exec(file.path);
    const stem = file.path.replace(SHARD, '').replace(SPLIT, '').replace(/\.gguf$/i, '');
    const promised = shard ? Number(shard[2]) : split?.[3] ? Number(split[3]) : 0;
    const group = groups.get(stem) ?? { stem, files: [], parts: 0 };
    group.files.push(file);
    group.parts = Math.max(group.parts, promised);
    groups.set(stem, group);
  }

  const sets = [...groups.values()].map((group): QuantSet => {
    const name = baseName(group.stem);
    const parts = Math.max(group.parts, group.files.length);
    return {
      key: group.stem,
      label: quantLabel(name) ?? quantLabel(group.stem) ?? name,
      name,
      files: group.files,
      size: group.files.reduce((sum, file) => sum + file.size, 0),
      parts,
      complete: group.files.length === parts,
    };
  });

  const seen = new Map<string, number>();
  for (const set of sets) seen.set(set.label, (seen.get(set.label) ?? 0) + 1);
  for (const set of sets) if ((seen.get(set.label) ?? 0) > 1) set.label = set.name;
  return sets.sort((a, b) => a.size - b.size || a.label.localeCompare(b.label));
}

/** Vision models need one projector beside the weights. F16 is the usual choice. */
export function pickProjector(files: ModelFile[]): ModelFile | null {
  const all = files.filter((file) => fileKind(file.path) === 'projector');
  return (
    all.find((file) => /(?:^|[-_.])f16(?=[-_.])/i.test(file.path)) ??
    all.sort((a, b) => a.size - b.size)[0] ??
    null
  );
}

export interface Preset {
  id: string;
  kind: 'all' | 'safetensors' | 'gguf';
  paths: Set<string>;
  size: number;
  quant?: QuantSet;
}

function preset(id: string, kind: Preset['kind'], files: ModelFile[], quant?: QuantSet): Preset {
  return {
    id,
    kind,
    quant,
    paths: new Set(files.map((file) => file.path)),
    size: files.reduce((sum, file) => sum + file.size, 0),
  };
}

export function buildPresets(files: ModelFile[]): Preset[] {
  const presets = [preset('all', 'all', files)];
  const companions = files.filter((file) => isCompanion(file.path));
  const safetensors = files.filter((file) => fileKind(file.path) === 'safetensors');
  if (safetensors.length) {
    presets.push(preset('safetensors', 'safetensors', [...safetensors, ...companions]));
  }
  const projector = pickProjector(files);
  for (const quant of quantSets(files)) {
    const extra = projector ? [projector] : [];
    presets.push(preset(`gguf:${quant.key}`, 'gguf', [...quant.files, ...companions, ...extra], quant));
  }
  return presets;
}

/** The most useful start: safetensors, then Q4_K_M, then everything. */
export function defaultPreset(presets: Preset[]): Preset | undefined {
  return (
    presets.find((p) => p.kind === 'safetensors') ??
    presets.find((p) => p.quant?.label === 'Q4_K_M') ??
    presets.find((p) => p.kind === 'gguf') ??
    presets[0]
  );
}

export function sameSelection(a: ReadonlySet<string>, b: ReadonlySet<string>): boolean {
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

export function buildTree(files: ModelFile[], sort: FileSort, descending: boolean): TreeFolder {
  const root: TreeFolder = { type: 'folder', name: '', path: '', size: 0, files: [], children: [] };
  const folders = new Map<string, TreeFolder>([['', root]]);
  for (const file of files) {
    const parts = file.path.split('/');
    let current = root;
    root.files.push(file);
    root.size += file.size;
    for (let i = 0; i < parts.length - 1; i += 1) {
      const path = parts.slice(0, i + 1).join('/');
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
  for (const folder of folders.values()) {
    folder.children.sort((a, b) => {
      if (a.type !== b.type) return a.type === 'folder' ? -1 : 1;
      const byName = a.name.localeCompare(b.name, 'en', { numeric: true });
      return direction * (sort === 'size' ? a.size - b.size || byName : byName);
    });
  }
  return root;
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
