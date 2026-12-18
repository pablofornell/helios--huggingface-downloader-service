<script lang="ts">
  import CopyButton from './CopyButton.svelte';

  // Text to copy, on one line: it scrolls in its box. Without a text yet, its place is kept.
  let { id, text, label, copyLabel, describedby }: { id: string; text: string | null; label: string; copyLabel: string; describedby?: string } = $props();
</script>

<div class="field relative flex h-10 items-center rounded-ctl border border-line bg-sunk">
  <input
    {id}
    class="h-full min-w-0 flex-1 rounded-l-[inherit] bg-transparent pl-3 font-mono text-xs text-ellipsis text-ink"
    type="text"
    readonly
    value={text ?? ''}
    disabled={text === null}
    aria-label={label}
    aria-describedby={describedby}
    spellcheck="false"
    onfocus={(event) => event.currentTarget.select()}
  />
  {#if text === null}
    <span class="skeleton pointer-events-none absolute inset-y-0 left-3 my-auto h-3 w-1/2" aria-hidden="true"></span>
  {:else}
    <CopyButton {text} label={copyLabel} class="mx-1" />
  {/if}
</div>
