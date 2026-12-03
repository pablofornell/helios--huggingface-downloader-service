<script lang="ts">
  import Database from '@lucide/svelte/icons/database';
  import type { RepoKind } from '../api/types';
  import { S } from '../strings';

  // Only a dataset has a label. Everything without one is a model.
  let { kind, class: extra = '' }: { kind: RepoKind; class?: string } = $props();
</script>

{#if kind === 'dataset'}
  <span class="chip font-sans font-normal {extra}" data-testid="kind-tag"><Database size={13} class="shrink-0 text-tag-audio" aria-hidden="true" />{S.kinds.one.dataset}</span>
{/if}
