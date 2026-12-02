<script lang="ts">
  import type { Snippet } from 'svelte';

  let {
    labelledby,
    class: extra = '',
    role = 'dialog',
    onclose,
    children,
  }: {
    labelledby: string;
    class?: string;
    role?: 'dialog' | 'alertdialog';
    onclose: () => void;
    children: Snippet;
  } = $props();

  let element: HTMLDialogElement;

  $effect(() => {
    const opener = document.activeElement as HTMLElement | null;
    element.showModal();
    return () => {
      if (element.open) element.close();
      opener?.focus?.({ preventScroll: true });
    };
  });

  // A native modal lets Tab leave to the browser bar. Keep it inside instead.
  function onkeydown(event: KeyboardEvent) {
    if (event.key !== 'Tab') return;
    const items = [
      ...element.querySelectorAll<HTMLElement>(
        'a[href], button:not(:disabled), input:not(:disabled), select, textarea, [tabindex]:not([tabindex="-1"])',
      ),
    ].filter((item) => item.offsetParent !== null && item.tabIndex >= 0);
    const first = items[0];
    const last = items.at(-1);
    if (!first || !last) return;
    if (event.shiftKey && (document.activeElement === first || !element.contains(document.activeElement))) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions, a11y_click_events_have_key_events -->
<dialog
  bind:this={element}
  class="modal {extra}"
  {role}
  aria-labelledby={labelledby}
  {onkeydown}
  oncancel={(event) => {
    event.preventDefault();
    onclose();
  }}
  onclick={(event) => {
    if (event.target === element) onclose();
  }}
>
  {@render children()}
</dialog>
