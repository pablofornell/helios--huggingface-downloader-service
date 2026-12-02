import { expect, test } from '@playwright/test';
import { open } from './helpers';

test('signs in and reaches the app', async ({ page }) => {
  await open(page, '#/', 'login');
  const password = page.getByLabel('Password', { exact: true });
  await expect(password).toBeFocused();
  await expect(page.getByText('Helios module')).toHaveCount(1);
  await page.keyboard.press('Enter');
  await expect(page.getByRole('alert')).toHaveText('Enter the password.');
  await password.fill('wrong');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('alert')).toHaveText('That password is not correct.');
  await password.fill('sunrise');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('heading', { name: 'Find a model' })).toBeVisible();
});

test('shows the wait time when the server limits tries', async ({ page }) => {
  await open(page, '#/', 'login-limited');
  await page.getByLabel('Password', { exact: true }).fill('x');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('alert')).toContainText('Wait 42 seconds');
  await expect(page.locator('button[type=submit]')).toBeDisabled();
});

test('the password can be shown', async ({ page }) => {
  await open(page, '#/', 'login');
  await page.getByRole('button', { name: 'Show password' }).click();
  await expect(page.getByLabel('Password', { exact: true })).toHaveAttribute('type', 'text');
});

test('an expired session returns to login and keeps the page', async ({ page }) => {
  await open(page, '#/library', 'expired');
  await expect(page.getByRole('heading', { name: 'Library' })).toBeVisible();
  await page.waitForTimeout(800);
  await page.getByRole('link', { name: 'Settings', exact: true }).click();
  await expect(page.getByText('Your session ended.')).toBeVisible();
  await page.getByLabel('Password', { exact: true }).fill('sunrise');
  await page.keyboard.press('Enter');
  await expect(page.getByRole('heading', { name: 'Settings', level: 1 })).toBeVisible();
});

test('signs out', async ({ page }) => {
  await open(page);
  await page.getByRole('button', { name: 'Sign out' }).click();
  await expect(page.getByText('You are signed out.')).toBeVisible();
});

test('a server that is away gets its own screen and recovers', async ({ page }) => {
  await open(page, '#/', 'server-down');
  await expect(page.getByText('The HGDS server does not answer')).toBeVisible();
  await page.evaluate(() => (window as never as { __mock: { restore(): void } }).__mock.restore());
  await page.getByRole('button', { name: 'Try again now' }).click();
  await expect(page.getByRole('heading', { name: 'Find a model' })).toBeVisible();
});
