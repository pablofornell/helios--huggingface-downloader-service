<script lang="ts">
  // The picture of a publisher. The CSP allows no remote images, so the initials stand in for the avatar.
  let {
    name,
    label = null,
    size = 64,
    round = false,
    class: extra = '',
  }: {
    /** The name on the Hub. It gives the colour, so a publisher keeps it everywhere. */
    name: string;
    /** The full name, for the initials. */
    label?: string | null;
    size?: number;
    /** Users are round, organizations square, like on the Hub. */
    round?: boolean;
    class?: string;
  } = $props();

  const TONES = ['--tag-text', '--tag-vision', '--tag-audio', '--tag-multi', '--sun-ink', '--sky-rise-line', '--ok', '--sky-dusk'];

  function hash(text: string): number {
    let value = 0;
    for (const char of text.toLowerCase()) value = (value * 31 + char.charCodeAt(0)) >>> 0;
    return value;
  }

  const initials = $derived.by(() => {
    const words = (label?.trim() || name).split(/[\s._-]+/).filter((word) => /[\p{L}\p{N}]/u.test(word));
    const first = (word: string | undefined) => [...(word ?? '')].find((char) => /[\p{L}\p{N}]/u.test(char)) ?? '';
    // Two letters are too small to read on a small picture.
    const letters = words.length > 1 && size >= 32 ? first(words[0]) + first(words[1]) : first(words[0]);
    return (letters || name.charAt(0) || '?').toUpperCase();
  });
  const tone = $derived(`var(${TONES[hash(name) % TONES.length]})`);
</script>

<span
  class:round
  class="monogram inline-flex shrink-0 items-center justify-center font-semibold select-none {extra}"
  style:--tone={tone}
  style:--side="var(--monogram-size, {size}px)"
  style:--text={initials.length > 1 ? 0.36 : 0.48}
  aria-hidden="true"
  data-testid="monogram">{initials}</span
>

<style>
  .monogram {
    width: var(--side);
    height: var(--side);
    border-radius: max(3px, calc(var(--side) * 0.22));
    font-size: calc(var(--side) * var(--text));
    color: var(--tone);
    background: color-mix(in oklab, var(--tone) 14%, var(--surface));
    box-shadow: inset 0 0 0 1px color-mix(in oklab, var(--tone) 30%, transparent);
    letter-spacing: -0.02em;
    line-height: 1;
  }
  .monogram.round {
    border-radius: 999px;
  }
</style>
