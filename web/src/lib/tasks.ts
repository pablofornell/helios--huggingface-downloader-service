import AudioLines from '@lucide/svelte/icons/audio-lines';
import Box from '@lucide/svelte/icons/box';
import Eye from '@lucide/svelte/icons/eye';
import ImageIcon from '@lucide/svelte/icons/image';
import Languages from '@lucide/svelte/icons/languages';
import Layers from '@lucide/svelte/icons/layers';
import MessageSquareText from '@lucide/svelte/icons/message-square-text';
import Mic from '@lucide/svelte/icons/mic';
import ScanSearch from '@lucide/svelte/icons/scan-search';
import Sparkles from '@lucide/svelte/icons/sparkles';
import Table from '@lucide/svelte/icons/table';
import TextQuote from '@lucide/svelte/icons/text-quote';
import Video from '@lucide/svelte/icons/video';
import type { Component } from 'svelte';

type Icon = Component<{ size?: number; class?: string; 'aria-hidden'?: 'true' }>;
type Group = 'text' | 'multi' | 'vision' | 'audio' | 'other';

/** The tasks in the filter panel. Other tasks still show their own tag. */
export const TASK_GROUPS: { group: Exclude<Group, 'other'>; tasks: string[] }[] = [
  {
    group: 'text',
    tasks: ['text-generation', 'feature-extraction', 'sentence-similarity', 'text-classification', 'translation', 'summarization', 'text-ranking', 'fill-mask'],
  },
  { group: 'multi', tasks: ['image-text-to-text', 'any-to-any', 'audio-text-to-text', 'video-text-to-text', 'visual-question-answering'] },
  {
    group: 'vision',
    tasks: ['text-to-image', 'image-to-image', 'text-to-video', 'image-to-video', 'image-classification', 'object-detection', 'image-segmentation', 'depth-estimation'],
  },
  { group: 'audio', tasks: ['text-to-speech', 'automatic-speech-recognition', 'text-to-audio', 'audio-classification'] },
];

/** The same for datasets: values of `task_categories`. */
export const DATA_TASK_GROUPS: { group: Group; tasks: string[] }[] = [
  {
    group: 'text',
    tasks: ['text-generation', 'question-answering', 'text-classification', 'token-classification', 'text-retrieval', 'translation', 'summarization', 'feature-extraction'],
  },
  { group: 'multi', tasks: ['image-text-to-text', 'visual-question-answering', 'image-to-text', 'video-text-to-text'] },
  { group: 'vision', tasks: ['image-classification', 'object-detection', 'image-segmentation', 'text-to-image', 'text-to-video'] },
  { group: 'audio', tasks: ['automatic-speech-recognition', 'text-to-speech', 'audio-classification'] },
  { group: 'other', tasks: ['tabular-classification', 'tabular-regression', 'table-question-answering', 'time-series-forecasting', 'reinforcement-learning', 'robotics'] },
];

/** Values of the tag `format`. */
export const DATA_FORMATS = ['parquet', 'csv', 'json', 'text', 'arrow', 'imagefolder', 'audiofolder', 'webdataset'];

export const LIBRARIES = ['gguf', 'safetensors', 'transformers', 'diffusers', 'sentence-transformers', 'onnx', 'pytorch', 'mlx'];

const MULTI = new Set(['image-text-to-text', 'any-to-any', 'audio-text-to-text', 'video-text-to-text', 'visual-question-answering', 'document-question-answering', 'image-to-text']);
const AUDIO = new Set(['text-to-speech', 'text-to-audio', 'automatic-speech-recognition', 'audio-classification', 'audio-to-audio', 'voice-activity-detection']);
const TEXT = new Set(['text-generation', 'text2text-generation', 'feature-extraction', 'sentence-similarity', 'text-classification', 'token-classification', 'question-answering', 'fill-mask', 'summarization', 'translation', 'text-ranking', 'zero-shot-classification', 'text-retrieval', 'multiple-choice']);

function group(tag: string): Group {
  if (MULTI.has(tag)) return 'multi';
  if (AUDIO.has(tag)) return 'audio';
  if (TEXT.has(tag)) return 'text';
  if (/image|video|depth|object|mask|3d|keypoint/.test(tag)) return 'vision';
  return 'other';
}

const TONES: Record<Group, string> = {
  text: 'text-tag-text',
  multi: 'text-tag-multi',
  vision: 'text-tag-vision',
  audio: 'text-tag-audio',
  other: 'text-tag-other',
};

export const taskTone = (tag: string): string => `shrink-0 ${TONES[group(tag)]}`;

export function taskIcon(tag: string): Icon {
  if (tag === 'translation') return Languages as Icon;
  if (tag === 'feature-extraction' || tag === 'sentence-similarity') return Layers as Icon;
  if (tag === 'automatic-speech-recognition') return Mic as Icon;
  if (/detection|segmentation|mask-gen|depth|classification/.test(tag) && group(tag) === 'vision') return ScanSearch as Icon;
  if (/video/.test(tag) && group(tag) === 'vision') return Video as Icon;
  if (/tabular|table|time-series/.test(tag)) return Table as Icon;
  switch (group(tag)) {
    case 'text':
      return (tag === 'text-generation' ? MessageSquareText : TextQuote) as Icon;
    case 'multi':
      return (tag === 'any-to-any' ? Sparkles : Eye) as Icon;
    case 'vision':
      return ImageIcon as Icon;
    case 'audio':
      return AudioLines as Icon;
    default:
      return Box as Icon;
  }
}

/** Colored dot for the file format. */
export const FORMAT_DOTS: Record<string, string> = {
  parquet: 'bg-ok',
  'optimized-parquet': 'bg-ok',
  csv: 'bg-sun-strong',
  json: 'bg-tag-text',
  arrow: 'bg-sun',
  imagefolder: 'bg-tag-vision',
  audiofolder: 'bg-tag-audio',
  webdataset: 'bg-tag-multi',
  gguf: 'bg-tag-multi',
  safetensors: 'bg-ok',
  onnx: 'bg-tag-text',
  pytorch: 'bg-sun-strong',
  mlx: 'bg-tag-other',
  diffusers: 'bg-tag-vision',
  transformers: 'bg-sun',
  'sentence-transformers': 'bg-tag-audio',
};
