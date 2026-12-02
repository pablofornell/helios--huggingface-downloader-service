<script lang="ts">
  // The large form: the sun travels from the left horizon to the right one.
  import type { Snippet } from 'svelte';

  let {
    value,
    label,
    valueText,
    active = true,
    children,
  }: { value: number; label: string; valueText: string; active?: boolean; children: Snippet } = $props();

  const CX = 160;
  const CY = 152;
  const R = 118;
  const TICKS = 36;
  const LENGTH = Math.PI * R;

  const clamped = $derived(Math.max(0, Math.min(1, value)));
  const angle = $derived(Math.PI * (1 - clamped));
  const x = $derived(CX + R * Math.cos(angle));
  const y = $derived(CY - R * Math.sin(angle));
</script>

<div
  class="relative mx-auto w-full max-w-80"
  role="progressbar"
  aria-label={label}
  aria-valuemin="0"
  aria-valuemax="100"
  aria-valuenow={Math.floor(clamped * 100)}
  aria-valuetext={valueText}
>
  <svg viewBox="0 0 320 176" class="block w-full overflow-visible" aria-hidden="true">
    {#each { length: TICKS + 1 } as _, i (i)}
      <line
        x1={CX - R - 13}
        y1={CY}
        x2={CX - R - (i % 9 === 0 ? 24 : 19)}
        y2={CY}
        stroke={i / TICKS <= clamped && active ? 'var(--sun-strong)' : 'var(--line-strong)'}
        stroke-width={i % 9 === 0 ? 2 : 1.4}
        stroke-linecap="round"
        transform="rotate({(i * 180) / TICKS} {CX} {CY})"
      />
    {/each}
    <path
      d="M {CX - R} {CY} A {R} {R} 0 0 1 {CX + R} {CY}"
      fill="none"
      stroke="var(--line)"
      stroke-width="6"
      stroke-linecap="round"
    />
    <path
      d="M {CX - R} {CY} A {R} {R} 0 0 1 {CX + R} {CY}"
      fill="none"
      stroke={active ? 'var(--sun-strong)' : 'var(--line-strong)'}
      stroke-width="6"
      stroke-linecap="round"
      stroke-dasharray={LENGTH}
      stroke-dashoffset={LENGTH * (1 - clamped)}
      class="transition-[stroke-dashoffset] duration-500 ease-linear"
    />
    <line x1="8" y1={CY + 18} x2="312" y2={CY + 18} stroke="var(--line)" stroke-width="1.5" />
    <g transform="translate({x} {y})">
      <circle r="23" fill="var(--surface)" />
      <g class={active ? 'rays' : undefined}>
        {#each { length: 12 } as _, i (i)}
          <line
            x1="0"
            y1="-15.5"
            x2="0"
            y2="-19.5"
            stroke={active ? 'var(--sun-strong)' : 'var(--ink-3)'}
            stroke-width="2.2"
            stroke-linecap="round"
            transform="rotate({i * 30})"
          />
        {/each}
      </g>
      <circle
        r="11"
        fill={active ? 'var(--sun)' : 'var(--surface)'}
        stroke={active ? 'none' : 'var(--ink-3)'}
        stroke-width="2"
      />
    </g>
  </svg>
  <div class="absolute inset-x-0 bottom-[16%] flex flex-col items-center text-center">
    {@render children()}
  </div>
</div>

<style>
  .rays {
    animation: turn 14s linear infinite;
  }
  @keyframes turn {
    to {
      transform: rotate(360deg);
    }
  }
</style>
