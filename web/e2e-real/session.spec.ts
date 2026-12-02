import { expect, login, otherBrowser, signIn, test } from './fixtures';
import { PASSWORD } from './server.mjs';

test('a wrong password is refused, the right one opens the app', async ({ page, hds }) => {
  await page.goto(hds.server.url);
  await login(page, 'wrong');
  await expect(page.getByRole('alert')).toHaveText('That password is not correct.');
  await login(page);
  await expect(page.getByRole('heading', { name: 'Find a model for your server' })).toBeVisible();
  const cookie = (await page.context().cookies()).find((item) => item.name === 'hds_session');
  expect(cookie).toMatchObject({ httpOnly: true, sameSite: 'Strict' });
});

test('too many wrong passwords start a countdown', async ({ page, hds }) => {
  await page.goto(hds.server.url);
  for (let i = 0; i < 5; i += 1) {
    const answer = page.waitForResponse('**/api/login');
    await login(page, `wrong ${i}`);
    await answer;
    await expect(page.getByRole('button', { name: 'Sign in' })).toBeEnabled();
  }
  await login(page, PASSWORD);
  await expect(page.getByRole('alert')).toContainText('Too many tries. Wait');
  await expect(page.getByRole('button', { name: /Sign in \(\d+\)/ })).toBeDisabled();
});

test('logout ends the session in every tab of this browser, and only there', async ({ page, hds, browser }) => {
  await hds.ready();
  await signIn(page, hds.server);
  const tab = await page.context().newPage();
  await tab.goto(`${hds.server.url}/#/downloads`);
  await expect(tab.getByRole('heading', { name: 'Nothing is downloading' })).toBeVisible();
  const other = await otherBrowser(browser, hds.server, '#/downloads');
  await expect(other.getByRole('heading', { name: 'Nothing is downloading' })).toBeVisible();

  await page.getByRole('button', { name: 'Sign out' }).first().click();
  await expect(page.getByText('You are signed out.')).toBeVisible();
  // The server closes the stream of the other tab, so it learns about it without a click.
  await expect(tab.getByText('Your session ended.')).toBeVisible({ timeout: 20_000 });
  await page.reload();
  await expect(page.getByLabel('Password', { exact: true })).toBeVisible();
  await expect(other.getByRole('heading', { name: 'Nothing is downloading' })).toBeVisible();
  await expect(other.getByText('No connection to the server')).toBeHidden();
  await login(page);
  await expect(page.getByTestId('storage-pill')).toContainText('free');
  await other.context().close();
});

test('the server sends a strict CSP and safe headers', async ({ page, hds }) => {
  const answer = await page.goto(hds.server.url);
  const headers = answer!.headers();
  expect(headers['content-security-policy']).toContain("default-src 'self'");
  expect(headers['content-security-policy']).not.toContain('unsafe');
  expect(headers['x-frame-options']).toBe('DENY');
  expect((await page.request.get(`${hds.server.url}/downloads`)).status()).toBe(404);
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.reload();
  await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
});
