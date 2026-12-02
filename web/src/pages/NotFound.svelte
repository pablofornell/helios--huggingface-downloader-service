<script lang="ts">
  import { href } from '../lib/state/router.svelte';
  import EmptyState from '../lib/components/EmptyState.svelte';
  import { S } from '../lib/strings';
</script>

<div class="page pt-10">
  <h1 tabindex="-1" class="sr-only">{S.notFound.title}</h1>
  <EmptyState title={S.notFound.title} text={S.notFound.text}><a class="btn btn-primary" href={href.discover()}>{S.notFound.action}</a></EmptyState>
</div>
