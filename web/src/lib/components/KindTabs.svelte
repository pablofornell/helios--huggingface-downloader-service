<script lang="ts">
  import Box from '@lucide/svelte/icons/box';
  import Database from '@lucide/svelte/icons/database';
  import type { RepoKind } from '../api/types';
  import { count } from '../format';
  import { S } from '../strings';

  // Models | Datasets, as links: each list has its own address.
  let {
    current,
    link,
    label = S.kinds.label,
    counts = null,
    loading = false,
    onclick,
  }: {
    current: RepoKind;
    link: (kind: RepoKind) => string;
    label?: string;
    /** Numbers after the names. A missing number shows nothing. */
    counts?: Record<RepoKind, number | null> | null;
    /** The numbers are on their way: a placeholder keeps their place. */
    loading?: boolean;
    onclick?: () => void;
  } = $props();

  const KINDS: { kind: RepoKind; icon: typeof Box }[] = [
    { kind: 'model', icon: Box },
    { kind: 'dataset', icon: Database },
  ];
</script>

<nav class="page relative" aria-label={label}>
  <ul class="-ml-3 flex gap-1">
    {#each KINDS as item (item.kind)}
      {@const Icon = item.icon}
      {@const n = counts?.[item.kind]}
      <li>
        <a class="kind relative flex h-11 items-center gap-2 rounded-ctl px-3 font-semibold text-ink-2 hover:text-ink aria-[current=page]:text-ink" href={link(item.kind)} aria-current={item.kind === current ? 'page' : undefined} aria-label={!loading && n != null ? S.kinds.many[item.kind] + S.author.tabCount(n) : undefined} {onclick}>
          <Icon size={17} aria-hidden="true" />{S.kinds.many[item.kind]}{#if loading}<span class="skeleton h-5 w-8 rounded-full!" aria-hidden="true"></span>{:else if n != null}<span class="nums count rounded-full px-1.5 text-2xs leading-5 font-semibold" aria-hidden="true">{count(n)}</span>{/if}
        </a>
      </li>
    {/each}
  </ul>
</nav>

<style>
  .kind[aria-current='page']::after {
    content: '';
    position: absolute;
    inset: auto 0.75rem 0;
    height: 3px;
    border-radius: 3px 3px 0 0;
    background: var(--sun-strong);
  }
  .count {
    min-width: 1.75rem;
    text-align: center;
    background: var(--raised);
    color: var(--ink-2);
    box-shadow: inset 0 0 0 1px var(--line);
  }
  .kind[aria-current='page'] .count {
    background: var(--sun-soft);
    color: var(--sun-ink);
    box-shadow: inset 0 0 0 1px var(--sun-line);
  }
</style>
