<script lang="ts">
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import Info from '@lucide/svelte/icons/info';
  import TriangleAlert from '@lucide/svelte/icons/triangle-alert';
  import type { Snippet } from 'svelte';

  let {
    tone = 'info',
    title,
    children,
    actions,
    live = false,
  }: {
    tone?: 'info' | 'ok' | 'warn' | 'danger';
    title: string;
    children?: Snippet;
    actions?: Snippet;
    live?: boolean;
  } = $props();

  const Icon = $derived({ info: Info, ok: CircleCheck, warn: TriangleAlert, danger: CircleAlert }[tone]);
</script>

<div
  role={live ? 'alert' : undefined}
  class={[
    'flex flex-wrap items-start gap-x-4 gap-y-2 rounded-card border px-4 py-3',
    {
      info: 'border-info-line bg-info-soft',
      ok: 'border-ok-line bg-ok-soft',
      warn: 'border-sun-line bg-sun-soft',
      danger: 'border-danger-line bg-danger-soft',
    }[tone],
  ]}
>
  <div class="flex min-w-0 flex-1 basis-64 gap-2.5">
    <Icon
      size={19}
      aria-hidden="true"
      class={['mt-0.5 shrink-0', { info: 'text-info', ok: 'text-ok', warn: 'text-sun-ink', danger: 'text-danger' }[tone]].join(' ')}
    />
    <div class="min-w-0 text-ink-2">
      <p class="font-semibold text-ink">{title}</p>
      {@render children?.()}
    </div>
  </div>
  {#if actions}<div class="flex flex-wrap items-center gap-2 self-center">{@render actions()}</div>{/if}
</div>
