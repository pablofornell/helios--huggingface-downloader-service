<script lang="ts">
  let {
    value,
    label,
    tone = 'sun',
    thin = false,
  }: { value: number; label?: string; tone?: 'sun' | 'muted' | 'ok' | 'danger'; thin?: boolean } = $props();
  const pct = $derived(Math.max(0, Math.min(1, value)) * 100);
</script>

<div
  class="overflow-hidden rounded-full bg-line {thin ? 'h-1' : 'h-1.5'}"
  role={label ? 'progressbar' : undefined}
  aria-hidden={label ? undefined : 'true'}
  aria-label={label}
  aria-valuemin={label ? 0 : undefined}
  aria-valuemax={label ? 100 : undefined}
  aria-valuenow={label ? Math.floor(pct) : undefined}
>
  <div
    class={[
      'h-full rounded-full transition-[width] duration-500 ease-linear',
      { sun: 'bg-sun-strong', muted: 'bg-ink-3', ok: 'bg-ok', danger: 'bg-danger' }[tone],
    ]}
    style:width="{pct}%"
  ></div>
</div>
