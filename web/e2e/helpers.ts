import { expect, type Page } from '@playwright/test';

export const ORION = '#/model/quantfield/Orion-8B-Instruct-GGUF';
export const AURORA = '#/model/northwind/Aurora-30B-Instruct';

export async function open(page: Page, hash = '#/', scenario = 'default', freeze = true): Promise<void> {
  await page.goto(`/?scenario=${scenario}${freeze ? '&freeze=1' : ''}${hash}`);
}

export const SOLSTICE = '#/model/meridian-ai/Solstice-70B';
export const POLARIS = '#/model/polaris/Polaris-2B-mlx-4bit';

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

/** The handle that the mock gives to tests. */
export interface World {
  restore(): void;
  drop(): void;
  silence(on: boolean): void;
  change(model: string, patch: { state?: string; done_bytes?: number }, tell?: boolean): void;
  streams(): { open: number; opened: number };
  /** `query` is the part of the address from `?`, if there is one. */
  requests: { method: string; path: string; query?: string; body: Record<string, unknown> | null }[];
  hang(path: string): void;
  hold(request: string): void;
  release(request: string): void;
  held(request: string): number;
  lose(request: string): void;
  work(request: string): void;
  finish(request: string): void;
  fail(what: 'delete' | 'refresh' | 'link', on: boolean): void;
  changeForm(): void;
  refuseForm(): void;
  failAccess(on: boolean): void;
  decide(id: string, status: string): void;
}

export async function mock<T>(page: Page, use: (world: World) => T): Promise<T> {
  // The page loads the mock after its own code.
  await page.waitForFunction('window.__mock !== undefined');
  return page.evaluate(`(${use})(window.__mock)`) as Promise<T>;
}

/** The text is in the page, in the value of a field, or in the storage of the browser. `content()` has no field values. */
export async function holds(page: Page, text: string): Promise<boolean> {
  return page.evaluate((text) => {
    const fields = [...document.querySelectorAll<HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement>('input, textarea, select')];
    const all = [document.documentElement.outerHTML, ...fields.map((field) => field.value), JSON.stringify([{ ...localStorage }, { ...sessionStorage }])];
    return all.some((one) => one.includes(text));
  }, text);
}
