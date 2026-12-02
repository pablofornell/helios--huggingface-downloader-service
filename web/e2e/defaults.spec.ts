import { expect, test } from '@playwright/test';
import { buildPresets, defaultPreset, fileKind, quantSets } from '../src/lib/files';
import repos from './fixtures/repos.json' with { type: 'json' };

// Real file lists from Hugging Face (2 December 2026), and what a person would choose from each.
// Every answer was checked by hand against the list. Only model files are named here.
const parts = (n: number, name: (part: string) => string): string[] =>
  Array.from({ length: n }, (_, i) => name(`${String(i + 1).padStart(5, '0')}-of-${String(n).padStart(5, '0')}`));

const EXPECTED: Record<string, string[] | 'all' | null> = {
  // Draft models, MTP heads, LoRAs and other helpers are smaller than the model.
  'unsloth/Qwen3.8-27B-GGUF': ['Qwen3.8-27B-UD-Q4_K_M.gguf', 'mmproj-F16.gguf'],
  'unsloth/Qwen3.6-35B-A3B-GGUF': ['Qwen3.6-35B-A3B-UD-Q4_K_M.gguf', 'mmproj-F16.gguf'],
  'unsloth/gemma-4-26B-A4B-it-GGUF': ['gemma-4-26B-A4B-it-UD-Q4_K_M.gguf', 'mmproj-F16.gguf'],
  'unsloth/Inkling-2-Mini-GGUF': ['Inkling-2-Mini-UD-Q4_K_M.gguf', 'mmproj-F16.gguf'],
  'unsloth/Qwen3.8-Flash-Next-GGUF': [...parts(4, (part) => `UD-Q4_K_XL/Qwen3.8-Flash-Next-UD-Q4_K_XL-${part}.gguf`), 'mmproj-F16.gguf'],
  'JonathanColetti/Qwen3.8-27B-Uncensored-GGUF': ['Qwen3.8-27B-Uncensored-Q4_K_M.gguf', 'mmproj-Qwen3.8-27B-Uncensored-F16.gguf'],
  'CaryPalmer/Kintsugi-27B': ['Kintsugi-27B-12G.gguf'],
  'migtissera/Tess-4.5-26B-A3B-GGUF': ['Tess-4.5-Inkling-2-Mini-NVFP4.gguf', 'mmproj-Tess-4.5-Inkling-2-Mini-BF16.gguf'],
  'migtissera/Tess-4.5-27B-GGUF': ['Tess-4.5-27B-Q4_K_M.gguf', 'mmproj-Tess-4.5-27B-F16.gguf'],
  'HauhauCS/Qwen3.8-27B-Uncensored-HauhauCS-Aggressive-MTP-GGUF': [
    'Qwen3.8-27B-Uncensored-HauhauCS-Aggressive-Q4_K_P.gguf',
    'mmproj-Qwen3.8-27B-Uncensored-HauhauCS-Aggressive-BF16.gguf',
  ],
  'AtomicChat/Ternary-Bonsai-2.5-27B-Uncensored-GGUF': ['Ternary-Bonsai-2.5-27B-Uncensored-PTQ1_0.gguf'],
  'AtomicChat/Inkling-2-Mini-Uncensored-GGUF': ['Inkling-2-Mini-Uncensored-AD-Q4_K.gguf', 'mmproj-Inkling-2-Mini-Uncensored-F16.gguf'],
  'harness-hub/Inkling-2-Mini-pi-adapted-GGUF': ['Inkling-2-Mini-pi-adapted-Q8_0.gguf'],
  'Abiray/Inkling-2-Mini-Unbound-Uncensored-v3.1-GSQ-RCO-GGUF': [
    'Inkling-2-Mini-Unbound-Uncensored-v3.1-GSQ-RCO-IQ3_S.gguf',
    'mmproj-Inkling-2-Mini-BF16.gguf',
  ],
  'SC117/Qwen3.8-Flash-Next-GSQ-RCO-abliterated-GGUF': [
    ...parts(2, (part) => `IQ3_S/Qwen3.8-Flash-Next-GSQ-RCO-abliterated-IQ3_S-${part}.gguf`),
    'mmproj-Qwen3.8-Flash-Next-BF16.gguf',
  ],
  'turintech/gemma-4-E4B-it-Artemis-GGUF': ['gemma-4-E4B-it-Artemis-Q4_0.gguf', 'mmproj-F16.gguf'],
  'alesha-pro/Inkling-2-Mini-GSQ-RCO-Uncensored-GGUF': ['Inkling-2-Mini-GSQ-RCO-IQ3_S.gguf', 'mmproj-Inkling-2-Mini-BF16.gguf'],
  'ISTA-DASLab/Qwen3.8-27B-GSQ-RCO-GGUF': ['Qwen3.8-27B-GSQ-RCO-IQ3_S.gguf', 'mmproj-Qwen3.8-27B-BF16.gguf'],
  'huihui-ai/Huihui-DeepSeek-V4.1-Flash-1017-abliterated-GGUF': [
    ...parts(5, (part) => `UD-IQ1_S/DeepSeek-V4.1-Flash-1017-UD-IQ1_S-${part}.gguf`),
    'mmproj-BF16.gguf',
  ],
  'peculiar-ragdoll/Cyber-Tiel-Coder-35B-A3B-GGUF-MTP': ['Cyber-Tiel-Coder-35B-A3B-MTP-UD-Q4_K_M.gguf', 'mmproj-Q8_0.gguf'],
  // `iMatrix` in the name of a model of 17 GB.
  'cdiamond/Qwen3.8-27B-iMatrix-NVFP4-MTP-GGUF': ['Qwen3.8-27B-iMatrix-NVFP4-MTP.gguf', 'mmproj-Qwen3.8-27B-F16.gguf'],
  // A small safetensors file beside large GGUF files. Wan needs both of its halves.
  'QuantStack/Wan2.2-I2V-A14B-GGUF': [
    'HighNoise/Wan2.2-I2V-A14B-HighNoise-Q4_K_M.gguf',
    'LowNoise/Wan2.2-I2V-A14B-LowNoise-Q4_K_M.gguf',
  ],
  'Lucebox/LuceLoop-26B-Fast-GGUF': ['LuceLoop-26B-Fast-IQ4_NL.gguf'],
  'kandinskylab/Kandinsky-ImageSR-2.0-GGUF': ['Kandinsky-ImageSR-2.0-x1-Q8_0.gguf'],
  'sergiogmn/Inkling-2-Mini-Cyber-GGUF': ['Inkling-2-Mini-Cyber-IQ4_NL.gguf', 'mmproj-F16.gguf'],
  'farbodtavakkoli/OTel-2.0-Decision-26B-A4B-4bit': ['gguf/OTel-2.0-Decision-26B-A4B-Q4_K_M.gguf'],
  // No file is clearly the model: several different models, only helpers, or a part is missing.
  'Serveurperso/ACE-Step-1.5-GGUF': null,
  'Serveurperso/Qwen3-TTS-GGUF': null,
  'YatharthS/VelvetVoice': null,
  'unsloth/MiniMax-H3-GGUF': null,
  'orcarouter/Inkling-2-Mini-abliterated-GGUF': null,
  'harness-hub/Qwen3.8-27B-super-adapter-GGUF': null,
  'ISTA-DASLab/DeepSeek-V4.1-Flash-1017-GSQ-RCO-GGUF': null,
  // The plain cases.
  'Qwen/Qwen2.5-1.5B-Instruct-GGUF': ['qwen2.5-1.5b-instruct-q4_k_m.gguf'],
  'ai-sage/GigaChat4-708B-A41B-GGUF': parts(9, (part) => `GigaChat4-708B-A41B-Q4_K_M/GigaChat4-708B-A41B-Q4_K_M-${part}.gguf`),
  'google/gemma-4-12B-it-qat-q4_0-gguf': ['gemma-4-12b-it-qat-q4_0.gguf', 'mmproj-gemma-4-12b-it-qat-q4_0.gguf'],
  'mradermacher/Ornith-1.5-9B-uncensored-GGUF': ['Ornith-1.5-9B-uncensored.Q4_K_M.gguf', 'Ornith-1.5-9B-uncensored.mmproj-f16.gguf'],
  'city96/umt5-xxl-encoder-gguf': ['umt5-xxl-encoder-Q4_K_M.gguf'],
  'Qwen/Qwen3-8B': parts(5, (part) => `model-${part}.safetensors`),
  'openai-community/gpt2': ['model.safetensors'],
  'sentence-transformers/all-MiniLM-L6-v2': ['model.safetensors'],
  'mixedbread-ai/mxbai-embed-large-v1': ['model.safetensors'],
  'BAAI/bge-m3': 'all',
  'Systran/faster-whisper-small': 'all',
};

const isModelFile = (path: string) => /\.(?:gguf|safetensors|bin|pt|pth|onnx|h5|ot|msgpack|tflite)$/.test(path);

test('every list in the fixture has an answer', () => {
  expect(Object.keys(repos).sort()).toEqual(Object.keys(EXPECTED).sort());
  expect(Object.keys(repos).length).toBeGreaterThanOrEqual(34);
});

for (const [id, expected] of Object.entries(EXPECTED)) {
  test(`start choice: ${id}`, () => {
    const list = Object.entries((repos as unknown as Record<string, Record<string, number>>)[id]!);
    const files = list.map(([path, size]) => ({ path, size, lfs: size > 10_000_000 }));
    const start = defaultPreset(buildPresets(files));
    if (expected === null) expect(start).toBeUndefined();
    else if (expected === 'all') expect(start?.kind).toBe('all');
    else expect([...(start?.paths ?? [])].filter(isModelFile).sort()).toEqual([...expected].sort());
  });
}

const f = (path: string, size = 5e9) => ({ path, size, lfs: true });
const startOf = (...files: ReturnType<typeof f>[]) => defaultPreset(buildPresets(files));

test('helpers are never the start choice, whatever their name looks like', () => {
  for (const helper of [
    'mtp-Q4_K_M.gguf', 'MTP/x-Q4_K_M.gguf', 'x-draft-Q4_K_M.gguf', 'x-DFlash2-Q4_K_M.gguf', 'dspark-x-Q4_K_M.gguf',
    'x-lora-Q4_K_M.gguf', 'x-vae-Q4_K_M.gguf', 'text_encoder/x-Q4_K_M.gguf', 'text-encoders/x-Q4_K_M.gguf',
    't5xxl-Q4_K_M.gguf', 'clip_l-Q4_K_M.gguf', 'x-adapter-Q4_K_M.gguf', 'mmproj-x-Q4_K_M.gguf', 'x-eagle3-Q4_K_M.gguf',
  ]) {
    expect(startOf(f(helper, 1e9))?.id, helper).toBeUndefined();
    expect(startOf(f(helper, 1e9), f('x-Q8_0.gguf'))?.quant?.name, helper).toBe('x-Q8_0');
  }
});

test('the quantization counts, also when two sets have the same label', () => {
  const twice = [f('x-Q4_K_M.gguf'), f('x-mtp-Q4_K_M.gguf', 5.2e9), f('x-Q2_K.gguf', 3e9), f('x-mtp-Q2_K.gguf', 3.2e9)];
  expect(quantSets(twice).map((set) => set.quant).sort()).toEqual(['Q2_K', 'Q2_K', 'Q4_K_M', 'Q4_K_M']);
  expect(startOf(...twice)?.quant?.name).toBe('x-Q4_K_M');
  expect(startOf(f('x-UD-Q4_K_M.gguf'), f('x-UD-IQ1_S.gguf', 2e9))?.quant?.label).toBe('UD-Q4_K_M');
});

test('imatrix data and models made with it', () => {
  expect(fileKind('imatrix_unsloth.gguf', 5e9)).toBe('other');
  expect(fileKind('x.imatrix.gguf', 2e8)).toBe('other');
  expect(fileKind('x-imatrix-data.gguf', 2e7)).toBe('other');
  expect(fileKind('x-iMatrix-27B.gguf', 17e9)).toBe('gguf');
  expect(fileKind('x-imatrix-Q4_K_M.gguf', 4e9)).toBe('gguf');
  expect(fileKind('x-Q4_K_M-imatrix.gguf', 4e9)).toBe('gguf');
});

test('incomplete sets are never the start choice', () => {
  const half = [f('x-Q4_K_M-00001-of-00002.gguf'), f('x-Q5_K_M-00001-of-00002.gguf'), f('x-Q5_K_M-00002-of-00002.gguf')];
  expect(startOf(...half)?.quant?.label).toBe('Q5_K_M');
  expect(startOf(half[0]!)).toBeUndefined();
});

test('high and low noise halves belong together', () => {
  const sets = quantSets([
    f('High/w-HighNoise-Q4_K_M.gguf'),
    f('Low/w-LowNoise-Q4_K_M.gguf'),
    f('w_low_noise_14B_Q8_0-00001-of-00002.gguf'),
    f('w_low_noise_14B_Q8_0-00002-of-00002.gguf'),
    f('w_high_noise_14B_Q8_0.gguf'),
    f('w_low_noise_14B_Q4_0.gguf'),
  ]);
  const by = Object.fromEntries(sets.map((set) => [set.quant, set]));
  expect(by.Q8_0).toMatchObject({ parts: 3, complete: true });
  expect(by.Q4_0).toMatchObject({ parts: 2, complete: false });
  // One kind alone is a model like any other.
  expect(quantSets([f('w-HighNoise-Q4_K_M.gguf')])[0]).toMatchObject({ parts: 1, complete: true });
});

test('safetensors must be a large share beside GGUF files', () => {
  const gguf = [f('x-Q4_K_M.gguf', 5e9), f('x-Q8_0.gguf', 9e9)];
  expect(startOf(f('x.safetensors', 1e9), ...gguf)?.kind).toBe('gguf');
  expect(startOf(f('x.safetensors', 16e9), ...gguf)?.kind).toBe('safetensors');
  expect(startOf(f('vae/x.safetensors', 16e9), ...gguf)?.kind).toBe('gguf');
});
