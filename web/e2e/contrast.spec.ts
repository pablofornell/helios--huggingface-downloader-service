import { expect, test } from '@playwright/test';
import { open } from './helpers';

// [foreground, background, minimum]. 4.5 for text, 3 for controls and graphics.
const surfaces = ['bg', 'sunk', 'surface'];
const pairs: [string, string, number][] = [
  ...surfaces.flatMap((s): [string, string, number][] => [
    ['ink', s, 7],
    ['ink-2', s, 4.5],
    ['ink-3', s, 4.5],
    ['sun-ink', s, 4.5],
    ['ok', s, 4.5],
    ['danger', s, 4.5],
    ['sun-strong', s, 3],
    ['control', s, 3],
    ['tag-text', s, 4.5],
    ['tag-vision', s, 4.5],
    ['tag-audio', s, 4.5],
    ['tag-multi', s, 4.5],
  ]),
  ['ink-2', 'raised', 4.5],
  ['ink-3', 'raised', 4.5],
  ['sun-strong', 'sun-soft', 3],
  ['on-sun', 'sun', 7],
  ['on-sun', 'sun-hover', 7],
  ['ink', 'sun-soft', 7],
  ['ink-2', 'sun-soft', 4.5],
  ['sun-ink', 'sun-soft', 4.5],
  ['danger', 'sun-soft', 4.5],
  ['ink-2', 'danger-soft', 4.5],
  ['danger', 'danger-soft', 4.5],
  ['ink-2', 'info-soft', 4.5],
  ['info', 'info-soft', 4.5],
  ['ok', 'ok-soft', 4.5],
  ['ink-2', 'ok-soft', 4.5],
];

for (const theme of ['light', 'dark'] as const) {
  test(`token contrast in ${theme}`, async ({ page }) => {
    await page.emulateMedia({ colorScheme: theme });
    await open(page);
    await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
    const results = await page.evaluate((list) => {
      const probe = document.createElement('i');
      document.body.append(probe);
      const luminance = (token: string) => {
        probe.style.color = `var(--${token})`;
        const [r, g, b] = getComputedStyle(probe).color.match(/[\d.]+/g)!.map(Number).map((v) => {
          const c = v / 255;
          return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
        });
        return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
      };
      return list.map(([fg, bg, min]) => {
        const [a, b] = [luminance(fg), luminance(bg)].sort((x, y) => y - x);
        return { pair: `${fg} on ${bg}`, ratio: (a! + 0.05) / (b! + 0.05), min };
      });
    }, pairs);
    const low = results.filter((item) => item.ratio < item.min);
    expect(low.map((item) => `${item.pair}: ${item.ratio.toFixed(2)} < ${item.min}`)).toEqual([]);
  });
}
