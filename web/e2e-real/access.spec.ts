import { holds } from '../e2e/helpers';
import { expect, signIn, test } from './fixtures';

const SECRET = 'hf_typed_secret';

test('a token is checked, saved, used at once and removed', async ({ page, hgds }) => {
  const { server, hub } = hgds;
  await hgds.ready();
  hub.users.set(SECRET, 'ada');
  hub.add('acme/gated', { 'model.safetensors': 2000 }, { gated: 'auto' });
  await signIn(page, server, '#/settings');
  const card = page.getByTestId('token');
  await card.getByLabel('Access token').fill('hf_wrong');
  await card.getByRole('button', { name: 'Save token' }).click();
  await expect(card.getByRole('alert')).toContainText('Hugging Face does not know this token');
  await card.getByLabel('Access token').fill(SECRET);
  await card.getByRole('button', { name: 'Save token' }).click();
  await expect(card).toContainText('Signed in as ada');
  expect(await holds(page, SECRET)).toBe(false);
  await page.reload();
  await expect(card).toContainText('Signed in as ada');
  await page.goto(`${server.url}/#/model/acme/gated`);
  await expect(page.getByTestId('access')).toHaveAttribute('data-status', 'granted');
  await page.goto(`${server.url}/#/settings`);
  await card.getByRole('button', { name: 'Remove' }).click();
  await page.getByRole('button', { name: 'Remove token' }).click();
  await expect(card).toContainText('No token is set');
  expect(server.log()).not.toContain(SECRET);
});

test.describe('with a token', () => {
  test.use({ token: 'hf_test_token' });

  test('saved answers fill in the form, one click sends it, and the authors decide', async ({ page, hgds }) => {
    const { server, hub } = hgds;
    await hgds.ready();
    const model = hub.add('acme/gated', { 'model.safetensors': 2000 }, {
      gated: 'manual',
      access: 'none',
      card: {
        extra_gated_heading: 'Share your details',
        extra_gated_prompt: 'Read the [license](https://license.example/x).',
        extra_gated_button_content: 'Agree',
        extra_gated_fields: {
          'First Name': 'text',
          Country: 'country',
          geo: 'ip_location',
          'Team size': 'text',
          Use: { type: 'select', options: ['Research', { label: 'Other use', value: 'other' }] },
          'I accept the license': 'checkbox',
        },
      },
    });
    await signIn(page, server, '#/settings');
    const profile = page.getByTestId('access-profile');
    await profile.getByLabel('First name').fill('Ada');
    await profile.getByLabel('Country').selectOption('ES');
    await profile.getByRole('button', { name: 'Add a field' }).click();
    await profile.getByLabel('Field name 1').fill('team-size');
    await profile.getByLabel('Answer 1').fill('3');
    await profile.getByRole('button', { name: 'Save answers' }).click();
    await expect(page.getByTestId('announcer')).toContainText('Your answers are saved.');
    await page.reload();
    await expect(profile.getByLabel('First name')).toHaveValue('Ada');

    await page.goto(`${server.url}/#/model/acme/gated`);
    const panel = page.getByTestId('access');
    await expect(panel).toHaveAttribute('data-status', 'none');
    await page.getByRole('button', { name: 'Request access' }).click();
    const dialog = page.getByRole('dialog', { name: 'Request access' });
    await expect(dialog.getByTestId('filled')).toHaveCount(3);
    await expect(dialog.getByRole('checkbox')).not.toBeChecked();
    await dialog.getByRole('combobox', { name: 'Use' }).selectOption('other');
    await dialog.getByRole('checkbox').check();
    expect(model.asked).toEqual([]);
    await dialog.getByRole('button', { name: 'Agree', exact: true }).click();
    await expect(panel).toHaveAttribute('data-status', 'pending');
    expect(model.asked).toEqual([{ 'First Name': 'Ada', Country: 'ES', 'Team size': '3', Use: 'other', 'I accept the license': true }]);
    model.access = 'granted';
    await page.getByRole('button', { name: 'Check again' }).click();
    await expect(panel).toHaveAttribute('data-status', 'granted');
  });

  test('new terms of the authors are shown, and nothing is sent before a new click', async ({ page, hgds }) => {
    const { server, hub } = hgds;
    await hgds.ready();
    const model = hub.add('acme/gated', { 'a.bin': 2000 }, {
      gated: 'manual',
      access: 'none',
      card: { extra_gated_prompt: 'Old terms.', extra_gated_fields: { Name: 'text', Phone: 'text', 'I accept': 'checkbox' } },
    });
    await signIn(page, server, '#/model/acme/gated');
    await page.getByRole('button', { name: 'Request access' }).click();
    const dialog = page.getByRole('dialog', { name: 'Request access' });
    await dialog.getByRole('textbox', { name: 'Name', exact: true }).fill('Ada');
    await dialog.getByRole('textbox', { name: 'Phone', exact: true }).fill('1');
    await dialog.getByRole('checkbox').check();
    hub.changeCard(model, { extra_gated_prompt: 'New terms.', extra_gated_fields: { Name: 'text', Team: 'text', 'I accept': 'checkbox' } });
    await dialog.getByRole('button', { name: 'Accept and send request' }).click();
    await expect(dialog.getByTestId('form-changed')).toContainText('Nothing was sent.');
    await expect(dialog.getByTestId('terms')).toContainText('New terms.');
    await expect(dialog.getByRole('textbox', { name: 'Name', exact: true })).toHaveValue('Ada');
    await expect(dialog.getByRole('textbox', { name: 'Phone', exact: true })).toHaveCount(0);
    const read = dialog.getByRole('checkbox', { name: 'I have read the new terms', exact: true });
    const accept = dialog.getByRole('checkbox', { name: 'I accept', exact: true });
    await expect(read).not.toBeChecked();
    await expect(accept).not.toBeChecked();
    await dialog.getByRole('textbox', { name: 'Team', exact: true }).fill('Blue');
    await accept.check();
    await dialog.getByRole('button', { name: 'Accept and send request' }).click({ force: true });
    await expect(read).toBeFocused();
    await read.check();
    expect(model.asked).toEqual([]);
    await dialog.getByRole('button', { name: 'Accept and send request' }).click();
    await expect(page.getByTestId('access')).toHaveAttribute('data-status', 'pending');
    expect(model.asked).toEqual([{ Name: 'Ada', Team: 'Blue', 'I accept': true }]);
  });
});
