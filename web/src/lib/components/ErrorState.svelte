<script lang="ts">
  import type { ApiError } from '../api/client';
  import { explain, S } from '../strings';
  import EmptyState from './EmptyState.svelte';
  import type { Snippet } from 'svelte';

  let {
    error,
    title,
    text,
    onretry,
    children,
  }: {
    error: ApiError;
    title?: string;
    text?: string;
    onretry?: () => void;
    children?: Snippet;
  } = $props();

  const known = $derived(explain(error.code));
  const detail = $derived(
    error.retryAfter
      ? S.errors.retryIn(error.retryAfter)
      : error.code === 'offline'
        ? null
        : S.errors.server(error.message),
  );
</script>

<div role="alert">
  <EmptyState tone="error" title={title ?? known.title} text={text ?? known.text} {detail}>
    {#if onretry}<button type="button" class="btn" onclick={onretry}>{S.common.retry}</button>{/if}
    {@render children?.()}
  </EmptyState>
</div>
