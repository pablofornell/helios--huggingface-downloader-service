import { expect, type Page } from '@playwright/test';

export const ORION = '#/model/quantfield/Orion-8B-Instruct-GGUF';
export const AURORA = '#/model/northwind/Aurora-30B-Instruct';

export async function open(page: Page, hash = '#/', scenario = 'default', freeze = true): Promise<void> {
  await page.goto(`/?scenario=${scenario}${freeze ? '&freeze=1' : ''}${hash}`);
}

export async function testPath(page: Page, path: string): Promise<void> {
  await page.getByLabel('Folder path').fill(path);
  await page.getByRole('button', { name: 'Test', exact: true }).click();
  await expect(page.getByTestId('test-result')).toBeVisible();
}

export async function overflow(page: Page): Promise<number> {
  return page.evaluate(
    () => document.documentElement.scrollWidth - document.documentElement.clientWidth,
  );
}
