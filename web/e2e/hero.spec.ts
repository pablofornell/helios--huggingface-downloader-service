import { expect, test, type Page } from '@playwright/test';
import { here, HORIZON, placeOf, pointAt, skyAt, skyColor, sunPath, type Place } from '../src/lib/sun';
import { open } from './helpers';

const MADRID: Place = { lat: 40.4, lon: -3.7 };
const SYDNEY: Place = { lat: -33.9, lon: 151.2 };
const TROMSO: Place = { lat: 69.6, lon: 19 };
const MINUTE = 60_000;
const DAY = 1440 * MINUTE;
const at = (iso: string) => Date.parse(iso);

/** Minutes from the start of the local day to the first sunrise, solar noon and sunset. */
function times(midnight: string, place: Place) {
  const start = at(midnight);
  let rise = NaN;
  let set = NaN;
  let noon = 0;
  let top = -90;
  let before = skyAt(start, place);
  for (let i = 1; i < 1440; i++) {
    const sky = skyAt(start + i * MINUTE, place);
    if (sky.day && !before.day) rise = i;
    if (!sky.day && before.day) set = i;
    if (sky.elevation > top) [top, noon] = [sky.elevation, i];
    before = sky;
  }
  return { rise, noon, set, top };
}
const clock = (text: string) => Number(text.slice(0, 2)) * 60 + Number(text.slice(3));
function near(minutes: number, text: string, slack = 6) {
  expect(Math.abs(minutes - clock(text)), `${minutes} min against ${text}`).toBeLessThanOrEqual(slack);
}

test.describe('the model', () => {
  test('summer and winter in Madrid', () => {
    const summer = times('2026-06-21T00:00+02:00', MADRID);
    near(summer.rise, '06:45');
    near(summer.noon, '14:17');
    near(summer.set, '21:48');
    expect(summer.top).toBeCloseTo(73, 0);
    const winter = times('2026-12-21T00:00+01:00', MADRID);
    near(winter.rise, '08:34');
    near(winter.noon, '13:13');
    near(winter.set, '17:51');
    expect(winter.top).toBeCloseTo(26.2, 0);
  });

  test('a change of the clock moves noon on the clock, not in the sky', () => {
    for (const [before, after] of [['2026-03-28T00:00+01:00', '2026-03-30T00:00+02:00'], ['2026-10-24T00:00+02:00', '2026-10-26T00:00+01:00']] as const) {
      const a = times(before, MADRID);
      const b = times(after, MADRID);
      const hour = before.endsWith('+01:00') ? 60 : -60;
      for (const key of ['rise', 'noon', 'set'] as const) expect(Math.abs(b[key] - a[key] - hour), key).toBeLessThanOrEqual(5);
    }
    // The same moment gives the same sky, however the clock writes it.
    expect(skyAt(at('2026-07-01T14:00+02:00'), MADRID)).toEqual(skyAt(at('2026-07-01T12:00Z'), MADRID));
  });

  test('the southern half has summer in January', () => {
    const january = times('2026-01-15T00:00+11:00', SYDNEY);
    near(january.rise, '05:59');
    near(january.set, '20:08');
    const july = times('2026-07-15T00:00+10:00', SYDNEY);
    near(july.rise, '06:58');
    near(july.set, '17:05');
  });

  test('at the poles the sun or the moon goes round all day', () => {
    for (const lat of [TROMSO.lat, 89.9, 90, -90]) {
      for (const month of [6, 12]) {
        const start = at(`2026-${String(month).padStart(2, '0')}-21T00:00Z`);
        const skies = Array.from({ length: 1440 }, (_, i) => skyAt(start + i * MINUTE, { lat, lon: 19 }));
        expect(new Set(skies.map((sky) => sky.day)), `${lat} in ${month}`).toEqual(new Set([lat > 0 === (month === 6)]));
        expect(skies.every((sky) => sky.share >= 0 && sky.share <= 1 && Number.isFinite(sky.elevation))).toBe(true);
        expect(skies.filter((sky, i) => i && sky.share < skies[i - 1]!.share)).toHaveLength(1);
      }
    }
    const top = (iso: string) => skyAt(at(iso), { lat: 78, lon: 0 }).share;
    expect(top('2026-06-21T12:02Z')).toBeCloseTo(0.5, 2);
    expect(top('2026-12-21T23:58Z')).toBeCloseTo(0.5, 2);
  });

  test('day and night both go from 0 to 1, also over midnight and the new year', () => {
    for (const [midnight, place] of [['2026-12-31T00:00+01:00', MADRID], ['2026-06-20T00:00+10:00', SYDNEY], ['2026-03-20T00:00Z', { lat: 0, lon: 0 }]] as [string, Place][]) {
      let before = skyAt(at(midnight), place);
      const turns: boolean[] = [];
      const bad: string[] = [];
      for (let time = at(midnight) + MINUTE; time < at(midnight) + 2 * DAY; time += MINUTE) {
        const sky = skyAt(time, place);
        if (sky.day === before.day) {
          const step = sky.share - before.share;
          // A minute is 1/540 or less of a day or a night. The small slack covers the change of the date.
          if (step < 0.0009 || step > 0.002) bad.push(`${new Date(time).toISOString()}: ${step}`);
        } else {
          turns.push(sky.day);
          expect(before.share).toBeGreaterThan(0.995);
          expect(sky.share).toBeLessThan(0.005);
          expect(sky.elevation).toBeCloseTo(HORIZON, 0);
        }
        before = sky;
      }
      expect(bad).toEqual([]);
      expect(turns).toHaveLength(4);
    }
  });

  test('the place comes from the time zone, or from its offsets', () => {
    expect(placeOf('Europe/Madrid', 60, 120)).toEqual({ lat: 40, lon: -4 });
    expect(placeOf('America/Argentina/Buenos_Aires', -180, -180).lat).toBe(-35);
    expect(placeOf('Asia/Calcutta', 330, 330)).toEqual(placeOf('Asia/Kolkata', 330, 330));
    expect(placeOf('Europe/Nowhere', 60, 120)).toEqual({ lat: 40, lon: 15 });
    expect(placeOf('Pacific/Nowhere', 660, 600)).toEqual({ lat: -35, lon: 150 });
    expect(placeOf('UTC', 0, 0)).toEqual({ lat: 40, lon: 0 });
    expect(placeOf('', -300, -300)).toEqual({ lat: 40, lon: -75 });
    expect(Number.isFinite(here(new Date()).lat)).toBe(true);
  });

  test('the color follows the height of the sun', () => {
    const color = (day: boolean, elevation: number) => skyColor({ day, elevation });
    expect(color(true, HORIZON)).toContain('var(--sky-low) 0%, var(--sky-rise)');
    expect(color(true, 6)).toContain('var(--sky-low) 100%, var(--sky-rise)');
    expect(color(true, 9)).toContain('var(--sky-gold) 50%, var(--sky-low)');
    expect(color(true, 19)).toContain('var(--sky-noon) 50%, var(--sky-gold)');
    expect(color(true, 80)).toContain('var(--sky-noon) 100%');
    expect(color(false, HORIZON)).toContain('var(--sky-dusk) 100%');
    expect(color(false, -60)).toContain('var(--sky-dusk) 0%, var(--sky-night)');
    expect(color(true, -3)).toBe(color(true, HORIZON));
    expect(skyColor({ day: true, elevation: 9 }, '-line')).toContain('var(--sky-gold-line) 50%');
  });

  test('a hero with almost no width still has a path', () => {
    for (const width of [0, 1, 10, 63, 64, 65, 66, 70, 100, 200]) {
      const path = sunPath(width);
      expect(path.length, `${width}`).toBeGreaterThan(2);
      for (const share of [0, 0.3, 1]) {
        const { x, y } = pointAt(path, share * path.at(-1)!.s, 8);
        expect(Number.isFinite(x) && Number.isFinite(y), `${width}`).toBe(true);
      }
    }
  });

  test('the path bends everywhere, and most at the sides', () => {
    for (const width of [360, 390, 640, 768, 911, 912, 1280, 2200]) {
      const path = sunPath(width);
      const middle = (path.length - 1) / 2;
      const bends = path.slice(1).map((p, i) => (p.turn - path[i]!.turn) / (p.s - path[i]!.s));
      expect(Math.min(...bends), `${width}`).toBeGreaterThan(1 / 2000);
      expect(bends.filter((bend, i) => i > middle && bend < bends[i - 1]! - 1e-9)).toEqual([]);
      expect(bends.at(-1)! / bends[middle]!, `${width}`).toBeGreaterThan(1.3);
      expect(path.filter((p, i) => Math.abs(p.x + path[path.length - 1 - i]!.x - width) > 1e-6)).toEqual([]);
    }
    // Wide: the top is the old one (radius 864), and the last 100 px of height turn by more than 60 degrees.
    const path = sunPath(1280);
    const middle = (path.length - 1) / 2;
    expect((path[middle + 1]!.s - path[middle]!.s) / path[middle + 1]!.turn).toBeCloseTo(864, 0);
    const low = path.slice(middle).filter((p) => p.y > path.at(-1)!.y - 100);
    expect(((low.at(-1)!.turn - low[0]!.turn) * 180) / Math.PI).toBeGreaterThan(60);
  });
});

test.describe('the hero', () => {
  test.use({ timezoneId: 'Europe/Madrid' });

  const arc = (page: Page) => page.getByTestId('hero-arc');
  async function show(page: Page, iso: string) {
    await page.clock.setFixedTime(new Date(iso));
    await page.evaluate(() => document.dispatchEvent(new Event('visibilitychange')));
  }

  test('follows the local time', async ({ page }) => {
    await page.clock.setFixedTime(new Date('2026-06-21T14:17:00+02:00'));
    await open(page);
    await expect(arc(page)).toHaveAttribute('data-sky', 'day');
    await expect(arc(page)).toHaveAttribute('data-share', /^0\.(49|50)/);
    await expect(arc(page)).toHaveAttribute('aria-hidden', 'true');
    const colors = new Set<string>();
    for (const [iso, sky, low, high] of [
      ['2026-06-21T00:00:00+02:00', 'night', 0.2, 0.3],
      ['2026-06-21T06:00:00+02:00', 'night', 0.85, 1],
      ['2026-06-21T07:00:00+02:00', 'day', 0, 0.03],
      ['2026-06-21T08:00:00+02:00', 'day', 0.05, 0.1],
      ['2026-06-21T12:00:00+02:00', 'day', 0.3, 0.4],
      ['2026-06-21T20:00:00+02:00', 'day', 0.85, 0.9],
      ['2026-06-21T22:00:00+02:00', 'night', 0, 0.05],
      ['2026-12-21T08:00:00+01:00', 'night', 0.9, 1],
      ['2026-12-21T17:00:00+01:00', 'day', 0.88, 0.95],
      ['2026-12-21T20:00:00+01:00', 'night', 0.1, 0.2],
    ] as [string, string, number, number][]) {
      await show(page, iso);
      await expect(arc(page), iso).toHaveAttribute('data-sky', sky);
      const share = Number(await arc(page).getAttribute('data-share'));
      expect(share, iso).toBeGreaterThanOrEqual(low);
      expect(share, iso).toBeLessThanOrEqual(high);
      colors.add(await arc(page).evaluate((el) => (el as HTMLElement).style.getPropertyValue('--tone')));
    }
    expect(colors.size).toBeGreaterThan(6);
  });

  for (const width of [360, 390, 480, 640, 767, 768, 926, 927, 1024, 1280, 1920]) {
    test(`the sun is whole and touches nothing at ${width}px`, async ({ page }) => {
      await page.setViewportSize({ width, height: 800 });
      await page.clock.setFixedTime(new Date('2026-06-21T06:46:00+02:00'));
      await open(page);
      await expect(page.getByRole('heading', { level: 1 })).toBeVisible();
      await page.evaluate(() => document.fonts.ready);
      for (const date of ['2026-06-21', '2026-12-21']) {
        for (let minute = 0; minute < 1440; minute += 20) {
          const iso = new Date(Date.parse(`${date}T00:00:00Z`) + minute * MINUTE).toISOString();
          await show(page, iso);
          const gaps = await page.evaluate(() => {
            const hero = document.querySelector('.hero')!.getBoundingClientRect();
            const sun = document.querySelector('[data-testid=hero-sun]') as SVGGElement;
            const [, x, y] = sun.getAttribute('transform')!.match(/\(([\d.]+) ([\d.]+)\)/)!.map(Number);
            const cx = hero.left + x!;
            const cy = hero.top + y!;
            const range = document.createRange();
            range.selectNodeContents(document.querySelector('h1')!);
            const gap = (r: DOMRect) => Math.hypot(Math.max(r.left - cx, 0, cx - r.right), Math.max(r.top - cy, 0, cy - r.bottom));
            return {
              edge: Math.min(cx - hero.left, hero.right - cx, cy - hero.top, hero.bottom - cy),
              heading: gap(range.getBoundingClientRect()),
              search: gap(document.querySelector('.search')!.getBoundingClientRect()),
            };
          });
          // The rays end 22.2 px from the middle.
          for (const [what, gap] of Object.entries(gaps)) expect(gap, `${what} at ${iso}`).toBeGreaterThan(22.2 + (what === 'edge' ? 2 : 1));
        }
      }
    });
  }

  test('moves every minute, and catches up when the tab is shown', async ({ page }) => {
    await page.clock.install({ time: new Date('2026-06-21T10:00:00+02:00') });
    await open(page);
    await expect(arc(page)).toBeAttached();
    const share = async () => Number(await arc(page).getAttribute('data-share'));
    const first = await share();
    await page.clock.runFor(5 * MINUTE);
    await expect.poll(share).toBeGreaterThan(first + 0.004);

    const hide = (hidden: boolean) =>
      page.evaluate((value) => {
        Object.defineProperty(document, 'hidden', { configurable: true, get: () => value });
        document.dispatchEvent(new Event('visibilitychange'));
      }, hidden);
    await hide(true);
    const second = await share();
    await page.clock.runFor(30 * MINUTE);
    expect(await share()).toBe(second);
    await hide(false);
    await expect.poll(share).toBeGreaterThan(second + 0.03);
  });

  test('stops its timer when the page is left, and has no animation', async ({ page }) => {
    await page.addInitScript(() => {
      const running = new Set<unknown>();
      const set = window.setInterval.bind(window);
      const clear = window.clearInterval.bind(window);
      Object.assign(window, {
        minutes: running,
        setInterval: (run: () => void, wait: number) => {
          const id = set(run, wait);
          if (wait === 60_000 && new Error().stack!.includes('minute.svelte')) running.add(id);
          return id;
        },
        clearInterval: (id: number) => {
          running.delete(id);
          clear(id);
        },
      });
    });
    await open(page);
    await expect(arc(page)).toBeAttached();
    const timers = () => page.evaluate(() => (window as unknown as { minutes: Set<unknown> }).minutes.size);
    expect(await timers()).toBe(1);
    expect(await arc(page).evaluate((el) => el.getAnimations({ subtree: true }).length)).toBe(0);
    await page.evaluate(() => (location.hash = '#/library'));
    await expect(page.getByRole('heading', { name: 'Library' })).toBeVisible();
    expect(await timers()).toBe(0);
  });

  for (const theme of ['light', 'dark'] as const) {
    test(`its lines have contrast at all hours in ${theme}`, async ({ page }) => {
      await page.emulateMedia({ colorScheme: theme });
      await open(page);
      await expect(page.locator('html')).toHaveAttribute('data-theme', theme);
      const heights = Array.from({ length: 100 }, (_, i) => i - 30);
      const lines = heights.map((elevation) => skyColor({ day: elevation > HORIZON, elevation }, '-line'));
      const ratios = await page.evaluate((colors) => {
        const canvas = document.createElement('canvas').getContext('2d', { willReadFrequently: true })!;
        const probe = document.createElement('i');
        document.body.append(probe);
        const luminance = (color: string) => {
          probe.style.color = color;
          canvas.fillStyle = getComputedStyle(probe).color;
          canvas.fillRect(0, 0, 1, 1);
          const [r, g, b] = [...canvas.getImageData(0, 0, 1, 1).data].map((v) => {
            const c = v / 255;
            return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
          });
          return 0.2126 * r! + 0.7152 * g! + 0.0722 * b!;
        };
        const back = luminance('var(--sunk)');
        return colors.map((color) => {
          const front = luminance(color);
          return (Math.max(front, back) + 0.05) / (Math.min(front, back) + 0.05);
        });
      }, lines);
      const low = ratios.flatMap((ratio, i) => (ratio < 3 ? [`${heights[i]} degrees: ${ratio.toFixed(2)}`] : []));
      expect(low).toEqual([]);
    });
  }
});
