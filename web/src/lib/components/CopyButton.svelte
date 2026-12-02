<script lang="ts">
  import Check from '@lucide/svelte/icons/check';
  import Copy from '@lucide/svelte/icons/copy';
  import { copyText } from '../clipboard';
  import { S } from '../strings';

  let {
    text,
    label,
    visible = null,
    class: extra = '',
  }: { text: string; label: string; visible?: string | null; class?: string } = $props();

  let copied = $state(false);
  let timer: ReturnType<typeof setTimeout>;

  async function copy() {
    if (!(await copyText(text))) return;
    copied = true;
    clearTimeout(timer);
    timer = setTimeout(() => (copied = false), 1600);
  }
</script>

<button type="button" class="btn btn-ghost btn-sm {visible ? '' : 'btn-icon'} {extra}" aria-label={copied ? S.common.copied : label} title={label} onclick={copy}>
  {#if copied}<Check size={16} class="text-ok" aria-hidden="true" />{:else}<Copy size={16} aria-hidden="true" />{/if}
  {#if visible}{copied ? S.common.copied : visible}{/if}
</button>
