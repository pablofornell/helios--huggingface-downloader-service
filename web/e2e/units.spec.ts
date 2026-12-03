import { expect, test } from '@playwright/test';
import { dataKind, dataPresets, dataSplit, rowsOf, tagValues } from '../src/lib/datasets';
import { buildPresets, buildTree, countSelected, fileKind, pickProjector, quantSets, visibleRows } from '../src/lib/files';
import { bytes, duration, percent } from '../src/lib/format';
import { folderOf, hubUrl, parseInput, repoKey } from '../src/lib/modelref';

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
  expect(parseInput('huggingface.co/datasets')).toMatchObject({ kind: 'unsupported', what: 'link' });
  expect(parseInput('https://huggingface.co/datasets?sort=downloads')).toMatchObject({ kind: 'unsupported', what: 'link' });
  expect(parseInput('huggingface.co/spaces')).toMatchObject({ kind: 'unsupported', what: 'space' });
  // Pages that only datasets have. They do not mean the model `a`.
  for (const page of ['viewer', 'viewer/default/train', 'sql-console', 'embed/viewer']) {
    expect(parseInput(`https://huggingface.co/a/${page}`), page).toEqual({ kind: 'unsupported', what: 'link' });
  }
  expect(parseInput('https://huggingface.co/a/b/viewer')).toMatchObject({ kind: 'model', id: 'a/b' });
  expect(parseInput('https://huggingface.co/gpt2/discussions')).toMatchObject({ kind: 'model', id: 'gpt2' });
  expect(parseInput('llama 3')).toMatchObject({ kind: 'text' });
  expect(parseInput('a/b/c')).toMatchObject({ kind: 'text' });
  expect(parseInput('../x')).toMatchObject({ kind: 'text' });
});

test('dataset references', () => {
  const id = 'voigtstefan/sp500';
  for (const start of ['https://huggingface.co/', 'http://huggingface.co/', 'huggingface.co/', 'https://www.huggingface.co/', 'www.huggingface.co/', 'https://hf.co/', 'hf.co/', 'HTTPS://HuggingFace.co/', '//hf.co/', '']) {
    for (const [end, revision] of [
      ['', null],
      ['/', null],
      ['?library=pandas', null],
      ['#dataset-card', null],
      ['/viewer', null],
      ['/viewer/default/train?p=2', null],
      ['/discussions', null],
      ['/discussions/3#x', null],
      ['/tree/main', 'main'],
      ['/tree/main/year=2007', 'main'],
      ['/tree/v1.0?x=1', 'v1.0'],
      ['/blob/v2/year=2007/date=2007-06-27/part-0.parquet', 'v2'],
      ['/resolve/main/manifest.csv?download=true', 'main'],
      ['/raw/main/README.md', 'main'],
      ['/tree/refs%2Fpr%2F1', 'refs/pr/1'],
      ['/tree/refs/pr/1', 'refs/pr/1'],
      ['/blob/refs/convert/parquet/default/train/0000.parquet', 'refs/convert/parquet'],
    ] as const) {
      for (const name of [id, 'squad']) {
        const text = `${start}datasets/${name}${end}`;
        if (start || !/[?#]/.test(end)) expect(parseInput(text), text).toEqual({ kind: 'dataset', id: name, revision, explicit: true });
      }
    }
  }
  expect(parseInput(` https://huggingface.co/datasets/${id}\n`)).toMatchObject({ kind: 'dataset', id });
  expect(parseInput(`datasets/${id}@v1`)).toMatchObject({ kind: 'dataset', id, revision: 'v1' });
  expect(parseInput(`https://huggingface.co/datasets/${id}.git`)).toMatchObject({ kind: 'dataset', id });
  // owner/name alone means what the user looks at.
  expect(parseInput(id, 'dataset')).toEqual({ kind: 'dataset', id, revision: null, explicit: false });
  expect(parseInput(`https://huggingface.co/${id}`, 'dataset')).toMatchObject({ kind: 'model', explicit: true });
  expect(parseInput('spaces/a/b')).toMatchObject({ kind: 'unsupported', what: 'space' });
  for (const text of ['my datasets/a b', 'datasets/', 'foo https://huggingface.co/datasets/a/b', 'a datasets/b/c']) {
    expect(parseInput(text).kind, text).toBe('text');
  }
  for (const text of ['https://huggingface.co/datasets/../x', 'https://huggingface.co/datasets/a%2Fb/c', 'https://evil.example/huggingface.co/datasets/a/b', 'https://huggingface.co@evil.example/datasets/a/b', 'https://huggingface.co.evil.example/datasets/a/b', 'https://huggingface.co:8443x/datasets/a/b']) {
    expect(parseInput(text), text).toMatchObject({ kind: 'unsupported', what: 'link' });
  }
});

test('addresses: a model and a dataset with the same id stay apart', () => {
  expect(hubUrl('model', 'a/b')).toBe('https://huggingface.co/a/b');
  expect(hubUrl('dataset', 'a/b', 'refs/pr/1')).toBe('https://huggingface.co/datasets/a/b/tree/refs%2Fpr%2F1');
  expect(folderOf('dataset', 'squad')).toBe('datasets/squad');
  expect(repoKey('model', 'a/b')).not.toBe(repoKey('dataset', 'a/b'));
});

test('dataset files: kinds, parts and choices', () => {
  expect(['a/x.parquet', 'x.jsonl.gz', 'x.tsv', 'x.txt', 'x.PNG', 'x.flac', 's/0.tar', 'x.zip', 'README.md', 'dataset_infos.json', 'x.py', '.gitattributes', 'x.bin'].map(dataKind)).toEqual([
    'parquet', 'json', 'csv', 'text', 'image', 'audio', 'archive', 'archive', 'doc', 'doc', 'doc', 'other', 'other',
  ]);
  // Only whole names and text files are documents. Data can have such words in its name.
  expect(['README', 'readme.txt', 'LICENSE', 'licence.md', 'x/NOTICE.txt', 'CITATION.cff', 'changelog.rst', 'state.json'].map(dataKind)).toEqual(Array(8).fill('doc'));
  expect(['citations.parquet', 'license_plates.tar', 'notices/noticeboard.csv', 'citation.parquet', 'license.zip', 'changelog.jsonl', 'readme_texts.txt', 'paper.pdf', 'license.pdf', 'copying.mp4'].map(dataKind)).toEqual([
    'parquet', 'archive', 'csv', 'parquet', 'archive', 'json', 'text', 'other', 'other', 'video',
  ]);
  expect([...dataPresets([f('citations.parquet', 99), f('a.csv'), f('b.pdf', 50), f('README.md')]).find((one) => one.id === 'format:csv')!.paths]).toEqual(['a.csv', 'README.md']);
  expect(tagValues(['format:csv', 'format:json', 'format:csv'], 'format')).toEqual(['csv', 'json']);
  expect(['data/train-00000-of-00005.parquet', 'test/x.csv', 'dev.jsonl', 'train/part_test.csv', 'contest/x.csv', 'trainer.csv', 'x/validation/a/b.json'].map(dataSplit)).toEqual([
    'train', 'test', 'validation', 'test', null, null, 'validation',
  ]);
  const presets = dataPresets([f('README.md'), f('.gitattributes'), f('train.csv', 30), f('test.csv', 5), f('raw/all.jsonl', 99)]);
  expect(presets.map((one) => one.id)).toEqual(['all', 'format:json', 'format:csv', 'split:train', 'split:test']);
  expect([...presets[3]!.paths]).toEqual(['train.csv', 'README.md']);
  expect(presets.filter((one) => one.recommended).map((one) => one.id)).toEqual(['all']);
  // Nothing to choose, and nothing about weights.
  expect(dataPresets([f('a.parquet'), f('b.parquet')]).map((one) => one.id)).toEqual(['all']);
  expect(dataPresets([f('m-Q4_K_M.gguf'), f('m.safetensors')]).map((one) => one.id)).toEqual(['all']);
  expect([rowsOf(['size_categories:10M<n<100M']), rowsOf(['size_categories:n<1K']), rowsOf(['size_categories:n>1T']), rowsOf([])]).toEqual(['10M–100M', 'under 1K', 'over 1T', null]);
});

test('a tree of thousands of files joins folders that hold one thing', () => {
  const files = [f('README.md'), f('year=2007/date=1/part-0.parquet'), f('year=2007/date=2/part-0.parquet'), f('year=2008/date=1/a/b.parquet'), f('year=2008/date=1/a/c.parquet')];
  const rows = visibleRows(buildTree(files, 'name', false, true), () => true).map(({ node, depth }) => `${depth} ${node.type} ${node.name}`);
  expect(rows).toEqual([
    '0 folder year=2007', '1 file date=1/part-0.parquet', '1 file date=2/part-0.parquet',
    '0 folder year=2008/date=1/a', '1 file b.parquet', '1 file c.parquet',
    '0 file README.md',
  ]);
  const counts = countSelected(files, new Set(['year=2008/date=1/a/b.parquet', 'README.md']));
  expect([counts.get(''), counts.get('year=2008'), counts.get('year=2008/date=1/a'), counts.get('year=2007')]).toEqual([2, 1, 1, undefined]);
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
