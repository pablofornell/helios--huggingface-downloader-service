<script lang="ts">
  import { live } from '../state/live.svelte';
  import { href, router } from '../state/router.svelte';
  import { S } from '../strings';
  import Notice from './Notice.svelte';

  const bad = $derived(
    live.storage && live.storage.state !== 'ok' && live.storage.state !== 'not_configured' ? live.storage.state : null,
  );
</script>

{#if live.connection === 'lost' || bad}
  <div class={['page space-y-3 pt-4', (router.route.name === 'discover' || router.route.name === 'repo' || router.route.name === 'author') && 'pb-4']}>
    {#if live.connection === 'lost'}
      <Notice tone="danger" title={S.connection.lostTitle} live>
        <p>{S.connection.lostText}</p>
      </Notice>
    {/if}
    {#if bad}
      <Notice tone="warn" title={S.storage.bannerTitle[bad]} live>
        <p>{S.storage.bannerText[bad]}</p>
        {#if live.storage?.message}<p class="mt-1 font-mono text-xs [overflow-wrap:anywhere]">{live.storage.message}</p>{/if}
        {#snippet actions()}
          {#if router.route.name !== 'settings'}<a class="btn btn-sm" href={href.settings()}>{S.storage.open}</a>{/if}
        {/snippet}
      </Notice>
    {/if}
  </div>
{/if}
