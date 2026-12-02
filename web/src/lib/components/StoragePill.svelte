<script lang="ts">
  import HardDrive from '@lucide/svelte/icons/hard-drive';
  import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
  import { bytes } from '../format';
  import { live } from '../state/live.svelte';
  import { href } from '../state/router.svelte';
  import { S } from '../strings';

  const storage = $derived(live.storage);
  const bad = $derived(storage != null && storage.state !== 'ok');
  const used = $derived(
    storage?.free_bytes != null && storage.total_bytes ? 1 - storage.free_bytes / storage.total_bytes : null,
  );
  const low = $derived(storage?.free_bytes != null && storage.free_bytes < storage.reserve_bytes * 4);
  const detail = $derived(
    storage?.free_bytes != null && storage.total_bytes != null
      ? S.settings.freeOf(bytes(storage.free_bytes), bytes(storage.total_bytes))
      : (storage?.path ?? ''),
  );
</script>

<a
  href={href.settings()}
  class={[
    'flex h-9 shrink-0 items-center gap-2 rounded-ctl border px-2.5 text-sm font-semibold whitespace-nowrap',
    bad ? 'border-sun-line bg-sun-soft' : 'border-line hover:bg-raised',
    live.connection === 'lost' && 'opacity-60',
  ]}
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
