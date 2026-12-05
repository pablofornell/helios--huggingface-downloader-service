import { expect, test, type Page } from '@playwright/test';
import { mock, open, POLARIS, SOLSTICE } from './helpers';

const panel = (page: Page) => page.getByTestId('access');
const dialog = (page: Page) => page.getByRole('dialog', { name: 'Request access' });
const sent = async (page: Page) =>
  (await mock(page, (world) => world.requests)).filter((item) => item.method === 'POST' && item.path === '/access');

async function ask(page: Page, hash: string, scenario: string) {
  await open(page, hash, scenario);
  await page.getByRole('button', { name: 'Request access' }).click();
  await expect(dialog(page)).toBeVisible();
}

async function fillRest(page: Page) {
  const form = dialog(page);
  await form.getByRole('textbox', { name: 'Date of birth' }).fill('1990-01-31');
  await form.getByRole('combobox', { name: 'I want to use this model for' }).selectOption('Research');
  await form.getByRole('checkbox').check();
}

for (const [scenario, status, title] of [
  ['access-granted', 'granted', 'You have access to this model'],
  ['empty', 'none', 'You need access to download this model'],
  ['access-pending', 'pending', 'Your request waits for the authors'],
  ['access-rejected', 'rejected', 'The authors declined your request'],
  ['gated', 'no_token', 'This model needs a Hugging Face token'],
  ['access-unknown', 'unknown', 'HGDS could not check your access'],
  ['access-open', 'open', 'No request is needed'],
  ['access-fail', 'error', 'HGDS could not check your access'],
] as const) {
  test(`access state: ${status}`, async ({ page }) => {
    await open(page, SOLSTICE, scenario);
    await expect(panel(page)).toHaveAttribute('data-status', status);
    await expect(panel(page)).toContainText(title);
    const hub = panel(page).getByRole('link', { name: /Hugging Face/ });
    await expect(hub).toHaveAttribute('href', 'https://huggingface.co/meridian-ai/Solstice-70B');
    await expect(page.getByRole('button', { name: 'Request access' })).toHaveCount(status === 'none' ? 1 : 0);
    await expect(page.getByRole('link', { name: 'Add a token' })).toHaveCount(status === 'no_token' ? 1 : 0);
    const again = ['pending', 'rejected', 'unknown', 'error'].includes(status);
    await expect(page.getByRole('button', { name: 'Check again' })).toHaveCount(again ? 1 : 0);
    // One yellow button: the next step.
    await expect(page.locator('main .btn-primary')).toHaveCount(1);
    expect(await sent(page)).toEqual([]);
  });
}

test('a model that is not gated asks nothing', async ({ page }) => {
  await open(page, '#/model/northwind/Aurora-30B-Instruct', 'empty');
  await expect(page.getByTestId('file-table')).toBeVisible();
  await expect(panel(page)).toHaveCount(0);
  expect((await mock(page, (world) => world.requests)).some((item) => item.path === '/access')).toBe(false);
});

for (const width of [1280, 390]) {
  test(`the page does not move when the state comes, at ${width}px`, async ({ page }) => {
    test.setTimeout(90_000);
    await page.setViewportSize({ width, height: 800 });
    for (const scenario of ['empty', 'access-granted', 'gated', 'access-pending', 'access-rejected', 'access-unknown', 'access-fail']) {
      await open(page, '#/', scenario);
      await expect(page.getByTestId('storage-pill')).toContainText('1.24 TB');
      await mock(page, (world) => world.hold('GET /access'));
      await page.evaluate((hash) => { location.hash = hash; }, SOLSTICE);
      await expect(panel(page)).toHaveAttribute('data-status', 'checking');
      await expect.poll(() => mock(page, (world) => world.held('GET /access'))).toBe(1);
      const before = await panel(page).boundingBox();
      await mock(page, (world) => world.release('GET /access'));
      await expect(panel(page)).not.toHaveAttribute('data-status', 'checking');
      expect((await panel(page).boundingBox())!.height, scenario).toBe(before!.height);
    }
  });
}

test('the form: filled answers are marked, missing ones are listed', async ({ page }) => {
  await ask(page, SOLSTICE, 'empty');
  const form = dialog(page);
  await expect(form.getByRole('heading', { name: 'Request access' })).toBeFocused();
  await expect(form.getByRole('textbox', { name: 'First Name' })).toHaveValue('Ada');
  await expect(form.getByRole('combobox', { name: 'Country' })).toHaveValue('ES');
  await expect(form.getByRole('textbox', { name: 'Phone' })).toHaveValue('+34 600 000 000');
  await expect(form.getByTestId('filled')).toHaveCount(6);
  await form.getByRole('textbox', { name: 'First Name' }).fill('Grace');
  await expect(form.getByTestId('filled')).toHaveCount(5);
  const missing = form.getByTestId('missing');
  await expect(missing).toContainText('3 answers still missing:');
  await expect(missing.getByRole('listitem')).toHaveCount(3);
  await missing.getByRole('button', { name: 'Go to I want to use this model for' }).click();
  await expect(form.getByRole('combobox', { name: 'I want to use this model for' })).toBeFocused();
  await form.getByRole('textbox', { name: 'Last Name' }).fill('  ');
  await expect(missing).toContainText('4 answers still missing:');
  await form.getByRole('textbox', { name: 'Last Name' }).fill('Hopper');
  await fillRest(page);
  await expect(missing).toContainText('Everything is filled in.');
  expect(await sent(page)).toEqual([]);
});

test('only a click on the button sends, once, with exactly the fields', async ({ page }) => {
  await ask(page, SOLSTICE, 'empty');
  const form = dialog(page);
  const send = form.getByRole('button', { name: 'Submit', exact: true });
  await expect(send).toHaveAttribute('aria-disabled', 'true');
  await expect(send).toHaveAccessibleDescription(/accepts their terms in your name/);
  // Not ready: the click goes to the first field that is missing.
  await send.click({ force: true });
  await expect(form.getByRole('textbox', { name: 'Date of birth' })).toBeFocused();
  await fillRest(page);
  await form.getByRole('textbox', { name: 'First Name' }).fill(' Grace ');
  await page.keyboard.press('Enter');
  await form.getByRole('textbox', { name: 'Date of birth' }).focus();
  await page.keyboard.press('Enter');
  await form.getByRole('checkbox').focus();
  await page.keyboard.press('Enter');
  await page.waitForTimeout(250);
  expect(await sent(page)).toEqual([]);

  await mock(page, (world) => world.hold('POST /access'));
  await send.click();
  await expect(form.getByRole('button', { name: 'Sending' })).toBeVisible();
  await form.getByRole('button', { name: 'Sending' }).click({ force: true });
  await page.keyboard.press('Escape');
  await expect(form).toBeVisible();
  await expect.poll(() => mock(page, (world) => world.held('POST /access'))).toBe(1);
  await mock(page, (world) => world.release('POST /access'));
  await expect(form).toBeHidden();
  await expect(panel(page)).toHaveAttribute('data-status', 'pending');
  await expect(panel(page)).toBeFocused();
  await expect(page.getByTestId('announcer')).toContainText('Your request was sent to the authors.');
  const requests = await sent(page);
  expect(requests).toHaveLength(1);
  const { id, answers } = requests[0]!.body as { id: string; answers: Record<string, unknown> };
  expect(id).toBe('meridian-ai/Solstice-70B');
  expect(Object.values(answers)).toEqual(['Grace', 'Lovelace', '1990-01-31', 'ES', 'Analytical Engines', '+34 600 000 000', 'Research on my own server, not for sale.', 'research', true]);
});

test('a model that opens at once, with the standard button', async ({ page }) => {
  await open(page, POLARIS, 'access-auto');
  await expect(panel(page)).toContainText('You get it at once.');
  await page.getByRole('button', { name: 'Request access' }).click();
  await fillRest(page);
  await dialog(page).getByRole('button', { name: 'Accept and send request' }).click();
  await expect(panel(page)).toHaveAttribute('data-status', 'granted');
  await expect(page.getByTestId('announcer')).toContainText('You have access now.');
});

test('ticked boxes are marked, and the form still waits for the click', async ({ page }) => {
  await ask(page, SOLSTICE, 'access-ready');
  const form = dialog(page);
  await expect(form.getByRole('checkbox')).toBeChecked();
  await expect(form.getByText('Ticked by your profile')).toBeVisible();
  await expect(form.getByTestId('missing')).toContainText('Everything is filled in.');
  await page.waitForTimeout(250);
  expect(await sent(page)).toEqual([]);
  await form.getByRole('checkbox').uncheck();
  await expect(form.getByText('Ticked by your profile')).toBeHidden();
  await expect(form.getByTestId('missing')).toContainText('1 answer still missing:');
});

test('a form without terms and questions', async ({ page }) => {
  await ask(page, SOLSTICE, 'access-nothing');
  await expect(dialog(page)).toContainText('The authors wrote no terms here.');
  await expect(dialog(page)).toContainText('The authors ask no questions.');
  await dialog(page).getByRole('button', { name: 'Accept and send request' }).click();
  await expect(panel(page)).toHaveAttribute('data-status', 'pending');
  expect((await sent(page))[0]!.body).toEqual({ id: 'meridian-ai/Solstice-70B', form_id: 'form-access-nothing-1', answers: {} });
});

test('closing keeps the written answers; the focus goes back', async ({ page }) => {
  await ask(page, SOLSTICE, 'empty');
  await dialog(page).getByRole('textbox', { name: 'First Name' }).fill('Grace');
  await page.keyboard.press('Escape');
  await expect(dialog(page)).toBeHidden();
  const button = page.getByRole('button', { name: 'Request access' });
  await expect(button).toBeFocused();
  await button.click();
  await expect(dialog(page).getByRole('textbox', { name: 'First Name' })).toHaveValue('Grace');
  await dialog(page).getByRole('button', { name: 'Cancel' }).click();
  await expect(dialog(page)).toBeHidden();
  expect(await sent(page)).toEqual([]);
});

test('the words of strangers stay plain text with https links', async ({ page }) => {
  await ask(page, SOLSTICE, 'access-evil');
  const form = dialog(page);
  const terms = form.getByTestId('terms');
  await expect(terms.locator('script, img, iframe, b, h3')).toHaveCount(0);
  await expect(terms).toContainText('<b>text</b> for <your name>');
  await expect(terms).toContainText('huggingface.co (phish.example)'.replace(' (', ' (new tab) ('));
  const links = await terms.locator('a').evaluateAll((all) => all.map((a) => [(a as HTMLAnchorElement).href, a.getAttribute('rel'), a.getAttribute('target')]));
  expect(links).toEqual([
    ['https://license.example/full', 'noopener noreferrer nofollow', '_blank'],
    ['https://phish.example/login', 'noopener noreferrer nofollow', '_blank'],
  ]);
  expect(await terms.evaluate((el) => [...el.querySelectorAll('*')].flatMap((node) => node.getAttributeNames()).filter((name) => name.startsWith('on') || name === 'style'))).toEqual([]);
  await expect(form.getByRole('heading', { name: 'Agree', exact: true })).toBeVisible();
  await expect(form.getByRole('button', { name: 'Submit', exact: true })).toBeVisible();
  expect(await page.evaluate(() => 'hacked' in window)).toBe(false);
});

test('a refused request leads to Hugging Face', async ({ page }) => {
  await ask(page, SOLSTICE, 'access-refused');
  await fillRest(page);
  await dialog(page).getByRole('button', { name: 'Submit', exact: true }).click();
  const problem = dialog(page).getByTestId('access-problem');
  await expect(problem).toContainText('Hugging Face refused the request');
  await expect(problem).toContainText('This token cannot ask for access.');
  await expect(problem.getByRole('link', { name: /Hugging Face page/ })).toHaveAttribute('href', 'https://huggingface.co/meridian-ai/Solstice-70B');
  await expect(dialog(page).getByRole('checkbox')).toBeChecked();
});

test('a form that has changed is loaded again and keeps the answers', async ({ page }) => {
  await ask(page, SOLSTICE, 'access-changed');
  await dialog(page).getByRole('textbox', { name: 'First Name' }).fill('Grace');
  await fillRest(page);
  await dialog(page).getByRole('button', { name: 'Submit', exact: true }).click();
  const problem = dialog(page).getByTestId('access-problem');
  await expect(problem).toContainText('The form was not accepted');
  await problem.getByRole('button', { name: 'Load the form again' }).click();
  await expect(problem).toBeHidden();
  await expect(dialog(page).getByRole('textbox', { name: 'First Name' })).toHaveValue('Grace');
  await expect(dialog(page).getByRole('checkbox')).toBeChecked();
  expect(await sent(page)).toHaveLength(1);
  await dialog(page).getByRole('button', { name: 'Submit', exact: true }).click();
  await expect(panel(page)).toHaveAttribute('data-status', 'pending');
});

const read = (page: Page) => dialog(page).getByRole('checkbox', { name: 'I have read the new terms', exact: true });
const yes = (page: Page) => dialog(page).getByRole('checkbox', { name: /^By clicking Submit/ });
const changed = (page: Page) => dialog(page).getByTestId('form-changed');
const submit = (page: Page) => dialog(page).getByRole('button', { name: 'Submit', exact: true });

test('new terms: the form is loaded again, keeps what was written, and waits for a new click', async ({ page }) => {
  await ask(page, SOLSTICE, 'empty');
  const form = dialog(page);
  await form.getByRole('textbox', { name: 'First Name' }).fill('Grace');
  await fillRest(page);
  await mock(page, (world) => world.changeForm());
  await submit(page).click();
  await expect(changed(page)).toContainText('The authors changed this form');
  await expect(changed(page)).toContainText('Nothing was sent.');
  await expect(changed(page)).toBeInViewport({ ratio: 1 });
  await expect(form.getByRole('heading', { name: 'Request access' })).toBeFocused();
  await expect(form.getByTestId('terms')).toContainText('These terms are new.');
  await expect(form.getByTestId('access-problem')).toHaveCount(0);
  // What was written stays. The old question is gone, the new one is empty, the yes is asked again.
  await expect(form.getByRole('textbox', { name: 'First Name' })).toHaveValue('Grace');
  await expect(form.getByRole('textbox', { name: 'Date of birth' })).toHaveValue('1990-01-31');
  await expect(form.getByRole('combobox', { name: 'I want to use this model for' })).toHaveValue('research');
  await expect(form.getByRole('textbox', { name: 'Phone' })).toHaveCount(0);
  await expect(yes(page)).not.toBeChecked();
  await expect(read(page)).not.toBeChecked();
  await expect(form.getByTestId('missing').getByRole('listitem')).toHaveCount(3);
  await form.getByRole('textbox', { name: 'Reason 2' }).fill('Tests');
  await yes(page).check();
  await read(page).check();
  await page.waitForTimeout(400);
  expect(await sent(page)).toHaveLength(1);
  await expect(panel(page)).toHaveAttribute('data-status', 'none');
  await submit(page).click();
  await expect(panel(page)).toHaveAttribute('data-status', 'pending');
  const all = await sent(page);
  expect(all.map((item) => (item.body as { form_id: string }).form_id)).toEqual(['form-empty-1', 'form-empty-2']);
  expect((all[1]!.body as { answers: Record<string, unknown> }).answers).toMatchObject({ 'First Name': 'Grace', 'Reason 2': 'Tests' });
});

for (const scenario of ['access-terms', 'access-nothing']) {
  test(`new terms: more clicks on the button send nothing (${scenario})`, async ({ page }) => {
    await ask(page, SOLSTICE, scenario);
    const label = scenario === 'access-nothing' ? 'Accept and send request' : 'Submit';
    const send = dialog(page).getByRole('button', { name: label, exact: true });
    await expect(read(page)).toHaveCount(0);
    for (let round = 1; round <= 2; round += 1) {
      await mock(page, (world) => world.changeForm());
      await send.click();
      await expect(changed(page)).toContainText('The authors changed this form');
      await expect(dialog(page).getByTestId('terms')).toContainText(`Version ${round + 1} of the terms`);
      // The profile ticks its box, but that was a yes to the old text.
      for (const box of await dialog(page).getByRole('checkbox').all()) await expect(box).not.toBeChecked();
      await expect(send).toHaveAttribute('aria-disabled', 'true');
      for (let i = 0; i < 3; i += 1) await send.click({ force: true });
      await expect(read(page)).toBeFocused();
      await page.waitForTimeout(250);
      expect(await sent(page)).toHaveLength(round);
      // All but the new box.
      if (scenario === 'access-terms') await yes(page).check();
      await send.click({ force: true });
      await page.waitForTimeout(250);
      expect(await sent(page)).toHaveLength(round);
      await read(page).check();
      await expect(send).toHaveAttribute('aria-disabled', 'false');
    }
    await send.click();
    await expect(panel(page)).toHaveAttribute('data-status', 'pending');
    expect((await sent(page)).map((item) => (item.body as { form_id: string }).form_id)).toEqual([1, 2, 3].map((n) => `form-${scenario}-${n}`));
    expect(JSON.stringify(await sent(page))).not.toContain('new terms');
  });
}

test('new terms: the box stays needed after the dialog was closed, and after another error', async ({ page }) => {
  await ask(page, SOLSTICE, 'access-terms');
  await mock(page, (world) => world.changeForm());
  await submit(page).click();
  await expect(read(page)).not.toBeChecked();
  await page.keyboard.press('Escape');
  await page.getByRole('button', { name: 'Request access' }).click();
  await expect(changed(page)).toContainText('The authors changed this form');
  await expect(yes(page)).not.toBeChecked();
  await expect(read(page)).not.toBeChecked();
  await yes(page).check();
  await read(page).check();
  await mock(page, (world) => world.refuseForm());
  await submit(page).click();
  await dialog(page).getByRole('button', { name: 'Load the form again' }).click();
  await expect(dialog(page).getByTestId('access-problem')).toBeHidden();
  // The same form: the yes still counts.
  await expect(read(page)).toBeChecked();
  await mock(page, (world) => { world.refuseForm(); world.changeForm(); });
  await submit(page).click();
  await dialog(page).getByRole('button', { name: 'Load the form again' }).click();
  await expect(changed(page)).toContainText('The authors changed this form');
  await expect(read(page)).not.toBeChecked();
  await expect(yes(page)).not.toBeChecked();
});

test('new terms that are found by a check, after the old ones were open', async ({ page }) => {
  await ask(page, SOLSTICE, 'access-terms');
  await page.keyboard.press('Escape');
  await page.context().route('https://huggingface.co/**', (route) => route.fulfill({ body: 'ok' }));
  const other = page.waitForEvent('popup');
  await panel(page).getByRole('link', { name: /Hugging Face/ }).click();
  await (await other).close();
  await mock(page, (world) => world.changeForm());
  const asked = async () => (await mock(page, (world) => world.requests)).filter((item) => item.method === 'GET' && item.path === '/access').length;
  const before = await asked();
  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await expect.poll(asked).toBeGreaterThan(before);
  await expect(panel(page)).toHaveAttribute('aria-busy', 'false');
  await page.getByRole('button', { name: 'Request access' }).click();
  await expect(dialog(page).getByTestId('terms')).toContainText('These terms are new.');
  await expect(read(page)).not.toBeChecked();
  await expect(yes(page)).not.toBeChecked();
  await submit(page).click({ force: true });
  await page.waitForTimeout(250);
  expect(await sent(page)).toEqual([]);
});

test('new terms that do not load: nothing can be sent until they do', async ({ page }) => {
  await ask(page, SOLSTICE, 'access-ready');
  await mock(page, (world) => world.changeForm());
  await mock(page, (world) => { world.failAccess(true); world.hold('GET /access'); });
  await submit(page).click();
  await expect(dialog(page)).toContainText('The new form is loading.');
  await submit(page).click({ force: true });
  await mock(page, (world) => world.release('GET /access'));
  await expect(dialog(page).getByTestId('access-problem')).toContainText('the new form did not load');
  await expect(submit(page)).toHaveAttribute('aria-disabled', 'true');
  await submit(page).click({ force: true });
  await page.waitForTimeout(250);
  expect(await sent(page)).toHaveLength(1);
  await mock(page, (world) => world.failAccess(false));
  await dialog(page).getByRole('button', { name: 'Load the form again' }).click();
  await expect(changed(page)).toContainText('changed this form');
  await expect(dialog(page).getByTestId('terms')).toContainText('These terms are new.');
  expect(await sent(page)).toHaveLength(1);
});

test('a check in the background never changes the form on the screen', async ({ page }) => {
  await open(page, SOLSTICE, 'access-ready');
  // The first check must be answered: else the hold below catches it, not the one in the background.
  await expect(page.getByRole('button', { name: 'Request access' })).toBeVisible();
  await page.context().route('https://huggingface.co/**', (route) => route.fulfill({ body: 'ok' }));
  const other = page.waitForEvent('popup');
  await panel(page).getByRole('link', { name: /Hugging Face/ }).click();
  await (await other).close();
  await mock(page, (world) => { world.changeForm(); world.hold('GET /access'); });
  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await expect.poll(() => mock(page, (world) => world.held('GET /access'))).toBe(1);
  await page.getByRole('button', { name: 'Request access' }).click();
  await mock(page, (world) => world.release('GET /access'));
  await page.waitForTimeout(300);
  await expect(dialog(page).getByTestId('terms')).not.toContainText('These terms are new.');
  await submit(page).click();
  await expect(changed(page)).toContainText('changed this form');
  expect(((await sent(page))[0]!.body as { form_id: string }).form_id).toBe('form-access-ready-1');
});

test('closing while the new form loads: the old answer does not touch the next form', async ({ page }) => {
  await ask(page, SOLSTICE, 'access-ready');
  await mock(page, (world) => world.changeForm());
  await mock(page, (world) => world.hold('GET /access'));
  await submit(page).click();
  await expect(dialog(page)).toContainText('The new form is loading.');
  await page.keyboard.press('Escape');
  await expect(dialog(page)).toBeHidden();
  await page.getByRole('button', { name: 'Request access' }).click();
  await mock(page, (world) => world.release('GET /access'));
  await page.waitForTimeout(300);
  await expect(dialog(page).getByTestId('terms')).not.toContainText('These terms are new.');
  expect(await sent(page)).toHaveLength(1);
});

for (const close of ['Escape', 'Cancel'] as const) {
  test(`Escape while it is sending does not hide the error; then ${close} closes`, async ({ page }) => {
    await ask(page, SOLSTICE, 'access-ready');
    await mock(page, (world) => { world.hold('POST /access'); world.refuseForm(); });
    await submit(page).click();
    const sending = dialog(page).getByRole('button', { name: 'Sending' });
    await expect(sending).toBeVisible();
    for (let i = 0; i < 5; i += 1) {
      await page.keyboard.press('Escape');
      await page.waitForTimeout(60);
      await expect(dialog(page)).toBeVisible();
      await expect(sending).toBeFocused();
    }
    await page.evaluate(() => document.querySelector('dialog')!.close());
    await expect(dialog(page)).toBeVisible();
    expect(await page.evaluate(() => document.querySelector('dialog')!.matches(':modal'))).toBe(true);
    await mock(page, (world) => world.release('POST /access'));
    await expect(dialog(page).getByTestId('access-problem')).toContainText('The form was not accepted');
    if (close === 'Escape') await page.keyboard.press('Escape');
    else await dialog(page).getByRole('button', { name: 'Cancel' }).click();
    await expect(dialog(page)).toBeHidden();
    const button = page.getByRole('button', { name: 'Request access' });
    await expect(button).toBeFocused();
    await button.click();
    await expect(dialog(page)).toBeVisible();
    expect(await sent(page)).toHaveLength(1);
  });
}

test('a lost answer: check the state instead of sending twice', async ({ page }) => {
  await ask(page, SOLSTICE, 'access-lost');
  await fillRest(page);
  await submit(page).click();
  const problem = dialog(page).getByTestId('access-problem');
  await expect(problem).toContainText('It is not clear if your request arrived');
  await expect(submit(page)).toHaveAttribute('aria-disabled', 'true');
  await submit(page).click({ force: true });
  await page.waitForTimeout(250);
  expect(await sent(page)).toHaveLength(1);
  // A check that fails changes nothing.
  await mock(page, (world) => world.failAccess(true));
  await problem.getByRole('button', { name: 'Check again' }).click();
  await expect(problem).toContainText('Hugging Face is not reachable');
  await expect(problem).toContainText('It is not clear if your request arrived');
  await expect(submit(page)).toHaveAttribute('aria-disabled', 'true');
  await mock(page, (world) => world.failAccess(false));
  await problem.getByRole('button', { name: 'Check again' }).click();
  await expect(dialog(page)).toBeHidden();
  await expect(panel(page)).toHaveAttribute('data-status', 'pending');
  expect(await sent(page)).toHaveLength(1);
});

for (const close of ['Cancel', 'Escape'] as const) {
  test(`a lost answer and ${close}: the state is checked before a form can be opened again`, async ({ page }) => {
    await ask(page, SOLSTICE, 'access-lost');
    await fillRest(page);
    await submit(page).click();
    await expect(dialog(page).getByTestId('access-problem')).toBeVisible();
    await mock(page, (world) => world.failAccess(true));
    if (close === 'Escape') await page.keyboard.press('Escape');
    else await dialog(page).getByRole('button', { name: 'Cancel' }).click();
    await expect(dialog(page)).toBeHidden();
    await expect(panel(page)).toContainText('It is not clear if your request arrived');
    await expect(panel(page)).toBeFocused();
    const again = panel(page).getByRole('button', { name: 'Check again' });
    // The check failed: the warning stays, and nothing can be sent.
    await expect(again).toBeEnabled();
    await expect(page.getByRole('button', { name: 'Request access' })).toHaveCount(0);
    await mock(page, (world) => world.failAccess(false));
    await again.click();
    await expect(panel(page)).toHaveAttribute('data-status', 'pending');
    await expect(panel(page)).not.toContainText('It is not clear');
    expect(await sent(page)).toHaveLength(1);
  });
}

test('a lost request that never arrived can be sent after the check', async ({ page }) => {
  await ask(page, SOLSTICE, 'access-ready');
  await mock(page, (world) => world.drop());
  await submit(page).click();
  await expect(dialog(page).getByTestId('access-problem')).toBeVisible();
  await mock(page, (world) => world.restore());
  await page.keyboard.press('Escape');
  await expect(panel(page)).toContainText('You need access');
  await page.getByRole('button', { name: 'Request access' }).click();
  await submit(page).click();
  await expect(panel(page)).toHaveAttribute('data-status', 'pending');
});

test('an answer that comes after the page changed belongs to the old page', async ({ page }) => {
  await ask(page, SOLSTICE, 'access-ready');
  await mock(page, (world) => world.hold('POST /access'));
  await submit(page).click();
  await expect.poll(() => mock(page, (world) => world.held('POST /access'))).toBe(1);
  await page.evaluate((hash) => { location.hash = hash; }, POLARIS);
  await expect(panel(page)).toHaveAttribute('data-status', 'none');
  await expect(page.locator('main .btn-primary')).toHaveCount(1);
  await page.getByRole('button', { name: 'Request access' }).focus();
  await mock(page, (world) => world.release('POST /access'));
  await expect(page.getByTestId('announcer')).toContainText('Your request was sent to the authors.');
  // Nothing here changes: the next step is still the request.
  await expect(panel(page)).toHaveAttribute('data-status', 'none');
  await expect(page.locator('main .btn-primary')).toHaveCount(1);
  await expect(page.getByRole('button', { name: 'Request access' })).toBeFocused();
  // It says which one was meant.
  await expect(page.getByTestId('announcer')).toContainText('meridian-ai/Solstice-70B');
});

test('options with the same value or with spaces', async ({ page }) => {
  const errors: string[] = [];
  page.on('pageerror', (error) => errors.push(error.message));
  await ask(page, SOLSTICE, 'access-twins');
  const form = dialog(page);
  const select = form.getByRole('combobox', { name: 'I want to use this model for' });
  await expect(select.getByRole('option')).toHaveText(['Choose', 'Research', 'Science', 'Other']);
  await form.getByRole('textbox', { name: 'Date of birth' }).fill('1990-01-31');
  await select.selectOption({ label: 'Science' });
  await form.getByRole('checkbox').check();
  await submit(page).click();
  await expect(panel(page)).toHaveAttribute('data-status', 'pending');
  expect((await sent(page))[0]!.body).toMatchObject({ answers: { 'I want to use this model for': ' research ' } });
  expect(errors).toEqual([]);
});

test('Check again, and the way back from Hugging Face', async ({ page }) => {
  await open(page, SOLSTICE, 'access-pending');
  await expect(panel(page)).toHaveAttribute('data-status', 'pending');
  await page.getByRole('button', { name: 'Check again' }).click();
  await expect(page.getByTestId('announcer')).toContainText('Checked. Your request waits for the authors.');
  await page.context().route('https://huggingface.co/**', (route) => route.fulfill({ body: 'ok' }));
  const other = page.waitForEvent('popup');
  await panel(page).getByRole('link', { name: /Hugging Face/ }).click();
  await (await other).close();
  await mock(page, (world) => world.decide('meridian-ai/Solstice-70B', 'granted'));
  await page.evaluate(() => window.dispatchEvent(new Event('focus')));
  await expect(panel(page)).toHaveAttribute('data-status', 'granted');
});

test('a failed check can be repeated', async ({ page }) => {
  await open(page, SOLSTICE, 'access-fail');
  await page.getByRole('button', { name: 'Check again' }).click();
  await expect(panel(page)).toHaveAttribute('data-status', 'error');
  await expect(page.getByRole('button', { name: 'Check again' })).toBeEnabled();
});

test('refused models lead to the token, and refused downloads to the model', async ({ page }) => {
  await open(page, '#/model/a/b', 'hf-forbidden');
  await expect(page.getByRole('link', { name: 'Add a token' })).toBeVisible();
  await expect(page.getByRole('link', { name: /Open on Hugging Face/ })).toHaveAttribute('href', 'https://huggingface.co/a/b');
  await open(page, '#/downloads');
  await page.getByTestId('job-failed').getByRole('link', { name: 'See access' }).click();
  await expect(panel(page)).toBeVisible();
});

test('the dialog keeps the focus inside and the long text scrolls in it', async ({ page }) => {
  await ask(page, SOLSTICE, 'access-many');
  const terms = dialog(page).getByTestId('terms');
  expect(await terms.evaluate((el) => el.scrollHeight > el.clientHeight * 2)).toBe(true);
  await terms.focus();
  await page.keyboard.press('End');
  await expect.poll(() => terms.evaluate((el) => el.scrollTop)).toBeGreaterThan(100);
  await dialog(page).getByRole('button', { name: 'Show all of the text' }).focus();
  await page.keyboard.press('Enter');
  await expect(dialog(page).getByRole('button', { name: 'Show less' })).toBeFocused();
  expect(await terms.evaluate((el) => el.scrollHeight - el.clientHeight)).toBeLessThanOrEqual(1);
  await page.keyboard.press('Enter');
  await expect(dialog(page).getByRole('button', { name: 'Show all of the text' })).toBeFocused();
  for (let i = 0; i < 70; i += 1) {
    await page.keyboard.press('Tab');
    expect(await page.evaluate(() => Boolean(document.activeElement?.closest('dialog')))).toBe(true);
  }
});

for (const [width, height] of [[360, 640], [390, 780], [740, 360], [1280, 860]] as const) {
  test(`the dialog fits ${width} by ${height}, and the button can be reached`, async ({ page }) => {
    await page.setViewportSize({ width, height });
    await ask(page, SOLSTICE, 'access-many');
    const box = (await dialog(page).boundingBox())!;
    expect(box.x).toBeGreaterThanOrEqual(0);
    expect(box.y).toBeGreaterThanOrEqual(0);
    expect(box.x + box.width).toBeLessThanOrEqual(width);
    expect(box.y + box.height).toBeLessThanOrEqual(height);
    expect(await dialog(page).evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0);
    const send = dialog(page).getByRole('button', { name: 'Submit', exact: true });
    await send.scrollIntoViewIfNeeded();
    await expect(send).toBeInViewport({ ratio: 1 });
  });
}
