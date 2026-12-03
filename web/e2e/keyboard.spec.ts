import { expect, test } from '@playwright/test';
import { open } from './helpers';

test('skip link is first and moves the focus', async ({ page }) => {
  await open(page);
  await expect(page.getByTestId('models')).toBeVisible();
  await page.keyboard.press('Tab');
  await expect(page.getByRole('link', { name: 'Skip to content' })).toBeFocused();
  await page.keyboard.press('Enter');
  await expect(page.locator('main')).toBeFocused();
});

test('every focused element shows an outline', async ({ page }) => {
  await open(page);
  await expect(page.getByTestId('models')).toBeVisible();
  for (let i = 0; i < 24; i += 1) {
    await page.keyboard.press('Tab');
    const shown = await page.evaluate(() => {
      // Cards, the search box and chips draw the outline on a parent.
      for (let el: Element | null = document.activeElement; el && el !== document.body; el = el.parentElement) {
        const style = getComputedStyle(el);
        if (style.outlineStyle !== 'none' && parseFloat(style.outlineWidth) >= 2) return true;
      }
      return false;
    });
    expect(shown, `tab stop ${i + 1}`).toBe(true);
  }
});

test('palette: open, move, choose, close', async ({ page }) => {
  await open(page);
  await expect(page.getByTestId('models')).toBeVisible();
  await page.keyboard.press('Control+k');
  const input = page.getByRole('combobox');
  await expect(input).toBeFocused();
  await expect(page.getByRole('option').first()).toHaveAttribute('aria-selected', 'true');
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('ArrowDown');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('heading', { name: 'Downloads', level: 1 })).toBeFocused();
  await page.keyboard.press('Control+k');
  await page.keyboard.type('https://huggingface.co/fjord/rerank-fjord-m');
  await page.keyboard.press('Enter');
  await expect(page).toHaveURL(/#\/model\/fjord\/rerank-fjord-m/);
  await page.keyboard.press('Control+k');
  await page.keyboard.press('Escape');
  await expect(input).toHaveCount(0);
});

test('palette: search, commands, job actions and theme', async ({ page }) => {
  await open(page, '#/downloads');
  await expect(page.getByTestId('job-hero')).toBeVisible();
  await page.keyboard.press('Control+k');
  await page.keyboard.type('pause aurora');
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('job-paused')).toHaveCount(2);
  await page.keyboard.press('Control+k');
  await page.keyboard.type('theme: dark');
  await page.keyboard.press('Enter');
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
  await page.keyboard.press('Control+k');
  await page.keyboard.type('finetune');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('heading', { name: 'Results for “finetune”' })).toBeVisible();
});

test('dialogs keep the focus inside', async ({ page }) => {
  await open(page, '#/library');
  await page.getByRole('button', { name: /^Remove fjord/ }).click();
  for (let i = 0; i < 6; i += 1) {
    await page.keyboard.press(i % 3 === 2 ? 'Shift+Tab' : 'Tab');
    expect(await page.evaluate(() => Boolean(document.activeElement?.closest('dialog')))).toBe(true);
  }
});

test('a model can be downloaded with the keyboard only', async ({ page }) => {
  await open(page, '#/model/quantfield/Orion-8B-Instruct-GGUF', 'empty');
  await page.getByRole('radio', { name: /Q4_K_M/ }).focus();
  await page.keyboard.press('ArrowRight');
  await expect(page.getByRole('radio', { name: /Q5_K_S/ })).toBeChecked();
  const file = page.getByLabel('Select README.md');
  await file.focus();
  await page.keyboard.press('Space');
  await expect(file).not.toBeChecked();
  await page.getByRole('button', { name: 'Download', exact: true }).focus();
  await page.keyboard.press('Enter');
  await expect(page.getByTestId('announcer')).toContainText('was added');
});

test('unknown address', async ({ page }) => {
  await open(page, '#/nothing');
  await page.getByRole('link', { name: 'Go to Discover', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Find a model' })).toBeVisible();
});
