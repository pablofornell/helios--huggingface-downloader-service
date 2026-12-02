<script lang="ts">
  // The HGDS mark: a sun whose lowest ray is a download arrow.
  let { size = 28 }: { size?: number } = $props();
  const rays = [45, 90, 135, 225, 270, 315, 0];
</script>

<svg width={size} height={size} viewBox="0 0 32 32" fill="none" aria-hidden="true" class="shrink-0">
  <g stroke="var(--sun-strong)" stroke-width="2.2" stroke-linecap="round">
    {#each rays as angle (angle)}
      <line x1="16" y1="5.4" x2="16" y2="2.4" transform="rotate({angle} 16 14)" />
    {/each}
    <path d="M16 18.5V29.2M11.8 25.4 16 29.6l4.2-4.2" stroke-linejoin="round" />
  </g>
  <circle cx="16" cy="14" r="5.9" fill="var(--sun)" />
</svg>
