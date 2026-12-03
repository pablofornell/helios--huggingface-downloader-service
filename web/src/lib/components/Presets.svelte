<script lang="ts">
  import Check from '@lucide/svelte/icons/check';
  import type { Preset } from '../files';
  import { bytes } from '../format';
  import { S } from '../strings';

  let {
    presets,
    current,
    helpers,
    available,
    onpick,
  }: {
    presets: Preset[];
    current: string | null;
    /** The repository has helper files that are no choice here. */
    helpers: boolean;
    available: number | null;
    onpick: (preset: Preset) => void;
  } = $props();

  const broad = $derived(presets.filter((preset) => preset.kind === 'all' || preset.kind === 'safetensors'));
  const groups = $derived(
    [
      { title: S.model.presetFormat, text: S.model.presetFormatText, names: S.model.fileFormats, list: presets.filter((preset) => preset.kind === 'format') },
      { title: S.model.presetSplit, text: S.model.presetSplitText, names: S.model.splits, list: presets.filter((preset) => preset.kind === 'split') },
    ].filter((group) => group.list.length),
  );
  const quants = $derived(presets.filter((preset) => preset.kind === 'gguf'));
  const withProjector = $derived(
    quants.some((preset) => [...preset.paths].some((path) => /mmproj/i.test(path))),
  );
  const tooBig = (preset: Preset) => available != null && preset.size > available;
  const texts = {
    all: [S.model.presetAll, S.model.presetAllText],
    safetensors: [S.model.presetSafetensors, S.model.presetSafetensorsText],
  } as const;
</script>

{#snippet dot(on: boolean)}
  <span class={['flex size-4.5 shrink-0 items-center justify-center rounded-full border', on ? 'border-sun-strong bg-sun text-on-sun' : 'border-control']} aria-hidden="true">
    {#if on}<Check size={12} strokeWidth={3.5} />{/if}
  </span>
{/snippet}

<fieldset data-testid="presets">
  <legend class="mb-2.5 text-lg font-semibold">{S.model.choose}</legend>
  <div class="grid gap-2.5 sm:grid-cols-2">
    {#each broad as preset (preset.id)}
      {@const on = current === preset.id}
      <label class={['preset flex gap-3 rounded-card border px-3.5 py-2.5', on ? 'is-on' : 'border-line']}>
        <input class="proxy-input" type="radio" name="preset" checked={on} onchange={() => onpick(preset)} />
        <span class="mt-0.5">{@render dot(on)}</span>
        <span class="min-w-0 flex-1">
          <span class="flex flex-wrap justify-between gap-x-2"><span class="font-semibold">{texts[preset.kind as 'all'][0]}</span><span class="nums text-sm">{bytes(preset.size)}</span></span>
          <span class="block text-sm text-ink-2">{texts[preset.kind as 'all'][1]} · {S.model.filesIn(preset.paths.size)}{#if tooBig(preset)}<span class="font-semibold text-danger">{' · '}{S.model.tooBig}</span>{/if}</span>
        </span>
      </label>
    {/each}
  </div>
  {#each groups as group (group.title)}
    <div class="mt-4">
      <p class="font-semibold">{group.title}</p>
      <p class="text-sm text-ink-2">{group.text}</p>
      <div class="mt-2 grid grid-cols-[repeat(auto-fill,minmax(10.5rem,1fr))] gap-2">
        {#each group.list as preset (preset.id)}
          {@const on = current === preset.id}
          <label class={['preset flex items-center gap-2.5 rounded-ctl border px-2.5 py-1.5', on ? 'is-on' : 'border-line']}>
            <input class="proxy-input" type="radio" name="preset" checked={on} onchange={() => onpick(preset)} />
            {@render dot(on)}
            <span class="min-w-0">
              <span class="block text-sm font-semibold">{group.names[preset.label!] ?? preset.label}</span>
              <span class={['nums block text-xs', tooBig(preset) ? 'text-danger' : 'text-ink-2']}>
                {S.model.filesIn(preset.paths.size)}, {bytes(preset.size)}{#if tooBig(preset)}<span class="sr-only">{' '}{S.model.tooBig}</span>{/if}
              </span>
            </span>
          </label>
        {/each}
      </div>
    </div>
  {/each}
  {#if quants.length}
    <div class="mt-4">
      <p class="font-semibold">{S.model.presetGguf}</p>
      <p class="text-sm text-ink-2">{withProjector ? S.model.presetGgufProjector : S.model.presetGgufText}{#if helpers}{' '}{S.model.presetHelpers}{/if}</p>
      <div class="mt-2 grid grid-cols-[repeat(auto-fill,minmax(8.75rem,1fr))] gap-2" data-testid="quants">
        {#each quants as preset (preset.id)}
          {@const on = current === preset.id}
          {@const quant = preset.quant!}
          <label class={['preset flex items-center gap-2.5 rounded-ctl border px-2.5 py-1.5', quant.label.length > 13 && 'col-span-2', on ? 'is-on' : 'border-line']}>
            <input class="proxy-input" type="radio" name="preset" checked={on} onchange={() => onpick(preset)} />
            {@render dot(on)}
            <span class="min-w-0">
              <span class="block font-mono text-xs font-medium [overflow-wrap:anywhere]">{quant.label}</span>
              <span class={['nums block text-xs', tooBig(preset) ? 'text-danger' : 'text-ink-2']}>
                {bytes(quant.size)}{#if !quant.complete}<span class="text-danger">{', '}{S.model.incomplete(quant.files.length, quant.parts)}</span>{:else if quant.parts > 1}{', '}{S.model.parts(quant.parts)}{/if}
                {#if tooBig(preset)}<span class="sr-only">{S.model.tooBig}</span>{/if}
              </span>
            </span>
          </label>
        {/each}
      </div>
    </div>
  {/if}
</fieldset>

<style>
  .preset {
    background: var(--surface);
    transition:
      border-color 120ms,
      background-color 120ms;
  }
  .preset:hover {
    border-color: var(--line-strong);
  }
  .preset.is-on {
    border-color: var(--sun-strong);
    background: var(--sun-soft);
  }
</style>
