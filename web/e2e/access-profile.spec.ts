import { expect, test } from '@playwright/test';
import { mock, open } from './helpers';

const saved = async (page: Parameters<typeof mock>[0]) =>
  (await mock(page, (world) => world.requests)).filter((item) => item.method === 'PUT' && item.path === '/access-profile');

test('all answers are shown, edited and saved', async ({ page }) => {
  await open(page, '#/settings');
  const card = page.getByTestId('access-profile');
  await expect(card.getByLabel('First name')).toHaveValue('Ada');
  await expect(card.getByLabel('Country')).toHaveValue('ES');
  const save = card.getByRole('button', { name: 'Save answers' });
  await expect(save).toBeDisabled();
  await card.getByLabel('First name').fill('Grace');
  await expect(card).toContainText('You have unsaved changes.');
  await card.getByLabel('Last name').fill('Hopper');
  await card.getByLabel('Email').fill('grace@example.org');
  await card.getByLabel('Date of birth').fill('1906-12-09');
  await card.getByLabel('Country').selectOption({ label: 'United States' });
  await card.getByLabel('Organization').fill('Navy');
  await card.getByLabel('Job title').fill('Admiral');
  await card.getByLabel('Website').fill('https://example.org');
  await card.getByLabel('What you use models and datasets for').fill('Research');
  await card.getByRole('button', { name: 'Add a field' }).click();
  await expect(card.getByLabel('Field name 2')).toBeFocused();
  await card.getByLabel('Field name 2').fill('Team size');
  await card.getByLabel('Answer 2').fill('3');
  await card.getByRole('button', { name: 'Add a field' }).click(); // Stays empty and is left out.
  await card.getByRole('switch').check();
  await save.click();
  await expect(page.getByTestId('announcer')).toContainText('Your answers are saved.');
  await expect(save).toBeDisabled();
  expect((await saved(page)).map((item) => item.body)).toEqual([
    {
      first_name: 'Grace', last_name: 'Hopper', email: 'grace@example.org', date_of_birth: '1906-12-09', country: 'US',
      affiliation: 'Navy', job_title: 'Admiral', website: 'https://example.org', intended_use: 'Research', accept_terms: true,
      custom: [{ label: 'Phone', value: '+34 600 000 000' }, { label: 'Team size', value: '3' }],
    },
  ]);
  await expect(card.getByTestId('custom-rows').getByRole('listitem')).toHaveCount(2);
});

test('accepting in advance is off at first, and says what it does', async ({ page }) => {
  await open(page, '#/settings', 'profile-empty');
  const toggle = page.getByRole('switch', { name: 'Tick “I accept” boxes in advance' });
  await expect(toggle).not.toBeChecked();
  await expect(toggle).toHaveAccessibleDescription(/HGDS never sends a form by itself/);
  await expect(toggle).toBeEnabled();
  await toggle.focus();
  await page.keyboard.press('Space');
  await expect(toggle).toBeChecked();
  expect(await saved(page)).toEqual([]);
});

test('discard brings back what is saved', async ({ page }) => {
  await open(page, '#/settings');
  const card = page.getByTestId('access-profile');
  await card.getByLabel('First name').fill('Grace');
  await card.getByRole('button', { name: 'Remove Phone' }).click();
  await expect(card.getByRole('button', { name: 'Add a field' })).toBeFocused();
  await card.getByRole('button', { name: 'Discard changes' }).click();
  await expect(card.getByLabel('First name')).toHaveValue('Ada');
  await expect(card.getByLabel('Field name 1')).toHaveValue('Phone');
  await expect(card.getByRole('button', { name: 'Save answers' })).toBeDisabled();
});

test('wrong rows are explained and nothing is sent', async ({ page }) => {
  await open(page, '#/settings');
  const card = page.getByTestId('access-profile');
  const add = card.getByRole('button', { name: 'Add a field' });
  const save = card.getByRole('button', { name: 'Save answers' });
  await add.click();
  await card.getByLabel('Field name 2').fill('PHONE:');
  await card.getByLabel('Answer 2').fill('2');
  await add.click();
  await card.getByLabel('Answer 3').fill('no name');
  await add.click();
  await card.getByLabel('Field name 4').fill('Team');
  await save.click();
  await expect(card.getByText('This name is already in the list.')).toBeVisible();
  await expect(card.getByText('Write the name of the field.', { exact: true })).toBeVisible();
  await expect(card.getByText('Write the answer, or remove this field.')).toBeVisible();
  await expect(card.getByRole('alert')).toContainText('3 fields above need a change.');
  await expect(card.getByLabel('Field name 2')).toBeFocused();
  await card.getByRole('button', { name: 'Remove PHONE:' }).click();
  await expect(card.getByText('This name is already in the list.')).toBeHidden();
  expect(await saved(page)).toEqual([]);
});

test('half a date is not lost in silence', async ({ page }) => {
  await open(page, '#/settings');
  const card = page.getByTestId('access-profile');
  const date = card.getByLabel('Date of birth');
  await expect(date).toBeEnabled();
  await date.focus();
  await page.keyboard.type('12');
  await card.getByLabel('Email').focus();
  await card.getByRole('button', { name: 'Save answers' }).click();
  await expect(card.getByText('Enter a full date, or leave it empty.')).toBeVisible();
  expect(await saved(page)).toEqual([]);
});

test('the server refuses, and the typed answers stay', async ({ page }) => {
  await open(page, '#/settings', 'profile-refused');
  const card = page.getByTestId('access-profile');
  await card.getByLabel('Email').fill('wrong');
  await card.getByRole('button', { name: 'Save answers' }).click();
  await expect(card.getByRole('alert')).toContainText('The field email is not valid.');
  await expect(card.getByLabel('Email')).toHaveValue('wrong');
  await expect(card.getByRole('button', { name: 'Save answers' })).toBeEnabled();
});

test('a failed load can be tried again; the rest of the page works', async ({ page }) => {
  await open(page, '#/settings', 'profile-fail');
  const card = page.getByTestId('access-profile');
  await expect(card.getByRole('heading', { name: 'Your answers did not load' })).toBeVisible();
  await expect(page.getByTestId('token')).toContainText('Signed in as ada-l');
  await card.getByRole('button', { name: 'Try again' }).click();
  await expect(card.getByRole('heading', { name: 'Your answers did not load' })).toBeVisible();
});

test('the page does not move when the answers come', async ({ page }) => {
  await open(page, '#/', 'profile-empty');
  await expect(page.getByTestId('storage-pill')).toContainText('1.24 TB');
  await mock(page, (world) => world.hold('GET /access-profile'));
  await page.evaluate(() => { location.hash = '#/settings'; });
  const card = page.getByTestId('access-profile');
  await expect(card).toHaveAttribute('aria-busy', 'true');
  await expect(card.getByLabel('First name')).toBeDisabled();
  await expect.poll(() => mock(page, (world) => world.held('GET /access-profile'))).toBe(1);
  const before = await card.boundingBox();
  await mock(page, (world) => world.release('GET /access-profile'));
  await expect(card.getByLabel('First name')).toBeEnabled();
  expect((await card.boundingBox())!.height).toBe(before!.height);
});
