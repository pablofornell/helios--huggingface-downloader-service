<script lang="ts">
  import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
  import { confirm } from '../state/confirm.svelte';
  import { S } from '../strings';
  import Dialog from './Dialog.svelte';

  const request = $derived(confirm.request);
</script>

{#if request}
  <Dialog labelledby="confirm-title" role="alertdialog" onclose={() => confirm.answer(false)}>
    <div class="p-5 sm:p-6">
      <h2 id="confirm-title" class="text-xl font-semibold text-balance">{request.title}</h2>
      <div class="mt-3 space-y-3 text-ink-2">
        {#if request.warning}
          <p class="flex gap-2 rounded-ctl border border-sun-line bg-sun-soft px-3 py-2 text-ink">
            <TriangleAlert size={18} class="mt-0.5 shrink-0 text-sun-ink" aria-hidden="true" />
            <span>{request.warning}</span>
          </p>
        {/if}
        {#each request.paragraphs as text (text)}
          <p class="[overflow-wrap:anywhere]">{text}</p>
        {/each}
        {#if request.code}
          <p class="rounded-ctl border border-line bg-sunk px-3 py-2 font-mono text-xs text-ink [overflow-wrap:anywhere]">{request.code}</p>
        {/if}
      </div>
    </div>
    <div class="flex flex-col-reverse gap-2 border-t border-line bg-sunk px-5 py-3 sm:flex-row sm:justify-end sm:px-6">
      <button type="button" class="btn" onclick={() => confirm.answer(false)}>{request.cancelLabel ?? S.common.cancel}</button>
      <button
        type="button"
        class="btn {request.danger ? 'btn-solid-danger' : 'btn-primary'}"
        onclick={() => confirm.answer(true)}>{request.confirmLabel}</button>
    </div>
  </Dialog>
{/if}
