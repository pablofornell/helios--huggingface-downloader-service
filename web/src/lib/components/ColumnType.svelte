<script lang="ts">
  import Binary from '@lucide/svelte/icons/binary';
  import Braces from '@lucide/svelte/icons/braces';
  import CalendarClock from '@lucide/svelte/icons/calendar-clock';
  import Hash from '@lucide/svelte/icons/hash';
  import Shapes from '@lucide/svelte/icons/shapes';
  import ToggleLeft from '@lucide/svelte/icons/toggle-left';
  import Type from '@lucide/svelte/icons/type';
  import { family, FAMILY_TONE, type Family } from '../preview';

  // The icon of a Parquet type, in the color of its group. With `label`, the type name follows.
  let { type, label = false, size = 14, class: extra = '' }: { type: string; label?: boolean; size?: number; class?: string } = $props();

  const ICONS: Record<Family, typeof Type> = {
    text: Type,
    number: Hash,
    time: CalendarClock,
    bool: ToggleLeft,
    nested: Braces,
    binary: Binary,
    other: Shapes,
  };
  const group = $derived(family(type));
  const Icon = $derived(ICONS[group]);
</script>

<span class="inline-flex min-w-0 items-center gap-1.5 {extra}">
  <Icon {size} class="shrink-0 {FAMILY_TONE[group]}" aria-hidden="true" />
  {#if label}<span class="min-w-0 truncate font-mono text-2xs text-ink-2">{type}</span>{/if}
</span>
