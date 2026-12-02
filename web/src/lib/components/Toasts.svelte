<script lang="ts">
  import CircleAlert from '@lucide/svelte/icons/circle-alert';
  import CircleCheck from '@lucide/svelte/icons/circle-check';
  import Info from '@lucide/svelte/icons/info';
  import X from '@lucide/svelte/icons/x';
  import { toasts } from '../state/toasts.svelte';
  import { S } from '../strings';

  const icons = { ok: CircleCheck, error: CircleAlert, info: Info };
  const colors = { ok: 'text-ok', error: 'text-danger', info: 'text-info' };
</script>

<section
  aria-label={S.toasts}
  style:--lift="{toasts.lift}px"
  class="toasts pointer-events-none fixed inset-x-3 z-40 flex flex-col items-end gap-2 sm:right-5 sm:left-auto sm:w-96"
>
  {#each toasts.items as toast (toast.id)}
    {@const Icon = icons[toast.kind]}
    <!-- svelte-ignore a11y_no_static_element_interactions -->
    <div
      class="toast pointer-events-auto flex w-full items-start gap-3 rounded-card border border-line bg-surface py-2.5 pr-2 pl-4 shadow-pop"
      onpointerenter={() => toasts.hold(toast.id)}
      onpointerleave={() => toasts.release(toast.id)}
      onfocusin={() => toasts.hold(toast.id)}
      onfocusout={() => toasts.release(toast.id)}
    >
      <Icon size={20} class="mt-1.5 shrink-0 {colors[toast.kind]}" aria-hidden="true" />
      <div class="min-w-0 flex-1 py-1">
        <p class="font-semibold">{toast.title}</p>
        {#if toast.text}<p class="text-sm text-ink-2 [overflow-wrap:anywhere]">{toast.text}</p>{/if}
        {#if toast.action}
          <a class="link mt-1 inline-block text-sm" href={toast.action.href} onclick={() => toasts.dismiss(toast.id)}>{toast.action.label}</a>
        {/if}
      </div>
      <button type="button" class="btn btn-ghost btn-icon btn-sm" aria-label={S.common.dismiss} onclick={() => toasts.dismiss(toast.id)}>
        <X size={16} aria-hidden="true" />
      </button>
    </div>
  {/each}
</section>

<style>
  .toasts {
    bottom: calc(5rem + var(--lift));
  }
  @media (width >= 48rem) {
    .toasts {
      bottom: calc(1.25rem + var(--lift));
    }
  }
  .toast {
    animation: rise 180ms ease-out;
  }
  @keyframes rise {
    from {
      opacity: 0;
      transform: translateY(8px);
    }
  }
</style>
