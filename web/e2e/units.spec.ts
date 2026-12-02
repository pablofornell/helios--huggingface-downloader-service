import { expect, test } from '@playwright/test';
import { buildPresets, fileKind, pickProjector, quantSets } from '../src/lib/files';
import { bytes, duration, percent } from '../src/lib/format';
import { parseInput } from '../src/lib/modelref';

const f = (path: string, size = 10) => ({ path, size, lfs: true });

test('quantization labels', () => {
  const label = (path: string) => quantSets([f(path)])[0]?.label;
  expect(label('model-Q4_K_M.gguf')).toBe('Q4_K_M');
  expect(label('model.q8_0.gguf')).toBe('Q8_0');
  expect(label('model-UD-IQ1_S.gguf')).toBe('UD-IQ1_S');
  expect(label('Model-v0.3-Q4_0_4_4.gguf')).toBe('Q4_0_4_4');
  expect(label('model-UD-Q4_K_XL.gguf')).toBe('UD-Q4_K_XL');
  expect(label('model-fp16.gguf')).toBe('FP16');
  expect(label('gpt-F32.gguf')).toBe('F32');
  expect(label('odd.gguf')).toBe('odd');
  expect(label('Q5_K_M/model.gguf')).toBe('Q5_K_M');
});

test('split sets are grouped, and missing parts are seen', () => {
  const sets = quantSets([
    f('Q8/m-Q8_0-00001-of-00002.gguf'),
    f('Q8/m-Q8_0-00002-of-00002.gguf'),
    f('m-Q4_K_M-00001-of-00003.gguf'),
    f('old.Q6_K.gguf-split-a'),
    f('old.Q6_K.gguf-split-b'),
    f('tb.Q5_0.gguf.part1of2'),
    f('tb.Q5_0.gguf.part2of2'),
    f('mmproj-F16.gguf'),
  ]);
  const by = Object.fromEntries(sets.map((set) => [set.label, set]));
  expect(by.Q8_0).toMatchObject({ parts: 2, complete: true, size: 20 });
  expect(by.Q4_K_M).toMatchObject({ parts: 3, complete: false });
  expect(by.Q6_K).toMatchObject({ parts: 2, complete: true });
  expect(by.Q5_0).toMatchObject({ parts: 2, complete: true });
  expect(sets).toHaveLength(4);
});

test('two models with the same quantization stay apart', () => {
  const sets = quantSets([f('a-7b-Q4_K_M.gguf'), f('a-13b-Q4_K_M.gguf')]);
  expect(sets.map((set) => set.label).sort()).toEqual(['a-13b-Q4_K_M', 'a-7b-Q4_K_M']);
});

test('file kinds', () => {
  expect(fileKind('tokenizer.model')).toBe('tokenizer');
  expect(fileKind('chat_template.jinja')).toBe('tokenizer');
  expect(fileKind('config.json')).toBe('config');
  expect(fileKind('model.safetensors.index.json')).toBe('config');
  expect(fileKind('pytorch_model.bin.index.json')).toBe('weights');
  expect(fileKind('original/consolidated.00.pth')).toBe('weights');
  expect(fileKind('modeling_x.py')).toBe('support');
  expect(fileKind('.gitattributes')).toBe('other');
  expect(fileKind('imatrix.dat')).toBe('other');
  expect(fileKind('photo.png')).toBe('other');
});

test('presets keep companions and drop other weights', () => {
  const presets = buildPresets([f('config.json'), f('tokenizer.json'), f('a.safetensors'), f('b.bin'), f('m-Q4_K_M.gguf')]);
  expect(presets.map((preset) => preset.kind)).toEqual(['all', 'safetensors', 'gguf']);
  expect([...presets[1]!.paths].sort()).toEqual(['a.safetensors', 'config.json', 'tokenizer.json']);
  expect([...presets[2]!.paths].sort()).toEqual(['config.json', 'm-Q4_K_M.gguf', 'tokenizer.json']);
  expect(pickProjector([f('mmproj-BF16.gguf', 1), f('mmproj-F16.gguf', 5)])?.path).toBe('mmproj-F16.gguf');
});

test('model references', () => {
  expect(parseInput('a/b')).toMatchObject({ kind: 'model', id: 'a/b', explicit: false });
  expect(parseInput('a/b@v1')).toMatchObject({ kind: 'model', revision: 'v1' });
  expect(parseInput('huggingface.co/a/b.c/blob/main/x.json?download=1')).toMatchObject({ id: 'a/b.c', revision: 'main' });
  expect(parseInput('https://huggingface.co/a/b/tree/refs%2Fpr%2F1')).toMatchObject({ revision: 'refs/pr/1' });
  expect(parseInput('https://huggingface.co/spaces/a/b')).toMatchObject({ kind: 'unsupported', what: 'space' });
  expect(parseInput('https://huggingface.co/docs/x')).toMatchObject({ kind: 'unsupported', what: 'link' });
  expect(parseInput('https://evil.example/huggingface.co/a/b')).toMatchObject({ kind: 'unsupported' });
  expect(parseInput('https://huggingface.co.evil.example/a/b')).toMatchObject({ kind: 'unsupported' });
  // Every kind of link that names a revision opens that revision.
  for (const view of ['tree', 'blob', 'resolve', 'raw', 'commit', 'commits', 'blame']) {
    expect(parseInput(`https://huggingface.co/a/b/${view}/v2/x.json`), view).toMatchObject({ id: 'a/b', revision: 'v2' });
    expect(parseInput(`https://huggingface.co/gpt2/${view}/v2/x.json`), view).toMatchObject({ id: 'gpt2', revision: 'v2' });
  }
  expect(parseInput('https://huggingface.co/a/b/resolve/refs/pr/1/x.json')).toMatchObject({ revision: 'refs/pr/1' });
  expect(parseInput('https://huggingface.co/a/b/discussions/3')).toMatchObject({ id: 'a/b', revision: null });
  // Old models have no owner. Pages of the Hub are no models.
  expect(parseInput('huggingface.co/gpt2')).toMatchObject({ kind: 'model', id: 'gpt2', revision: null, explicit: true });
  expect(parseInput('https://huggingface.co/gpt2/')).toMatchObject({ kind: 'model', id: 'gpt2' });
  expect(parseInput('https://hf.co/gpt2?x=1')).toMatchObject({ kind: 'model', id: 'gpt2' });
  for (const page of ['', 'models', 'models?search=gpt2', 'docs', 'docs/hub', 'tasks', 'papers', 'blog', 'pricing', 'settings/tokens', 'Models', 'chat', 'collections/a/b', 'login']) {
    expect(parseInput(`https://huggingface.co/${page}`), page).toMatchObject({ kind: 'unsupported', what: 'link' });
  }
  expect(parseInput('huggingface.co/datasets')).toMatchObject({ kind: 'unsupported', what: 'dataset' });
  expect(parseInput('huggingface.co/spaces')).toMatchObject({ kind: 'unsupported', what: 'space' });
  expect(parseInput('llama 3')).toMatchObject({ kind: 'text' });
  expect(parseInput('a/b/c')).toMatchObject({ kind: 'text' });
  expect(parseInput('../x')).toMatchObject({ kind: 'text' });
});

test('numbers', () => {
  expect(bytes(0)).toBe('0 B');
  expect(bytes(999_600)).toBe('1.00 MB');
  expect(bytes(4_920_000_000)).toBe('4.92 GB');
  expect(bytes(null)).toBe('–');
  expect(percent(999, 1000)).toBe(99);
  expect(percent(0, 0)).toBe(100);
  expect(duration(59)).toBe('59 s');
  expect(duration(3599)).toBe('1 h');
  expect(duration(7500)).toBe('2 h 5 min');
  expect(duration(null)).toBe(null);
});
