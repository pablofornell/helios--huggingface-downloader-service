<script lang="ts">
  import HardDrive from '@lucide/svelte/icons/hard-drive';
  import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
  import { bytes } from '../format';
  import { live } from '../state/live.svelte';
  import { href } from '../state/router.svelte';
  import { S } from '../strings';
  import MeasureButton from './MeasureButton.svelte';

  const storage = $derived(live.storage);
  const bad = $derived(storage != null && storage.state !== 'ok');
  const used = $derived(
    storage?.free_bytes != null && storage.total_bytes ? 1 - storage.free_bytes / storage.total_bytes : null,
  );
  /** Without a folder there is nothing to measure. */
  const measurable = $derived(storage?.state !== 'not_configured');
  const low = $derived(storage?.free_bytes != null && storage.free_bytes < storage.reserve_bytes * 4);
  const detail = $derived(
    storage?.free_bytes != null && storage.total_bytes != null
      ? S.settings.freeOf(bytes(storage.free_bytes), bytes(storage.total_bytes))
      : (storage?.path ?? ''),
  );
</script>

<div
  class={[
    'flex h-9 shrink-0 items-stretch rounded-ctl border',
    bad ? 'border-sun-line bg-sun-soft' : 'border-line',
    live.connection === 'lost' && 'opacity-60',
  ]}
>
  <a
    href={href.settings()}
    class={['flex items-center gap-2 rounded-l-[inherit] px-2.5 text-sm font-semibold whitespace-nowrap max-lg:rounded-r-[inherit]', !measurable && 'rounded-r-[inherit]', !bad && 'hover:bg-raised']}
    aria-label={storage
      ? `${S.storage.pillLabel(S.storage.states[storage.state], detail)} ${S.storage.pillHint}`
      : `${S.storage.label}: ${S.storage.unknown}`}
    title={storage ? [S.storage.states[storage.state], storage.path, storage.message].filter(Boolean).join(' · ') : undefined}
    data-testid="storage-pill"
  >
    {#if bad}
      <TriangleAlert size={16} class="text-sun-ink" aria-hidden="true" />
    {:else}
      <HardDrive size={16} class="text-ink-3" aria-hidden="true" />
    {/if}
    {#if !storage}
      <span class="skeleton h-3.5 w-14"></span>
    {:else if storage.state !== 'ok'}
      <span>{S.storage.short[storage.state]}</span>
    {:else}
      <span class="nums">{bytes(storage.free_bytes)}<span class="hidden font-normal text-ink-3 xs:max-md:inline lg:inline">{' '}{S.storage.freeWord}</span></span>
      {#if used != null}
        <span class="hidden h-1.5 w-12 overflow-hidden rounded-full bg-line lg:block">
          <span class="block h-full rounded-full {low ? 'bg-danger' : 'bg-ink-3'}" style:width="{used * 100}%"></span>
        </span>
      {/if}
    {/if}
  </a>
  <!-- A narrower header has no room for it. The settings have the same button. -->
  {#if measurable}<MeasureButton size={15} class="hidden w-8 items-center justify-center rounded-r-[inherit] border-l text-ink-3 hover:bg-raised hover:text-ink lg:flex {bad ? 'border-sun-line' : 'border-line'}" />{/if}
</div>
