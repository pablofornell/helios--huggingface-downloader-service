import type { Access, AccessField, AccessProfile } from '../lib/api/types';

const LICENSE = `## Solstice Community License

Version 2.1, *released on 4 March*.

By clicking the button below, or by using any part of the **Solstice Materials**, you agree to be bound by this agreement.

1. You may use, copy and change the materials for research and for your own products.
2. You must keep this notice in all copies.
3. You must follow the [Acceptable Use Policy](https://meridian.example/use-policy) and the rules at https://meridian.example/rules.

### Privacy

The information you give is collected, stored, processed and shared as the [privacy notice](https://meridian.example/privacy) says.`;

const LONG = [
  LICENSE,
  ...Array.from({ length: 14 }, (_, i) => `#### Article ${i + 1}\n\nThe licensor grants you a limited, non-exclusive, worldwide, non-transferable and royalty-free right under its intellectual property in the materials to use, reproduce, distribute, copy, create derivative works of, and make modifications to the materials.\nThis line ends the article.`),
].join('\n\n');

const EVIL = `<h3>Welcome <script>window.hacked = 1</script></h3>
<img src="x" onerror="window.hacked = 1"><p>Read <a href="javascript:window.hacked=1" onclick="window.hacked=1">this</a>,
<a href='https://license.example/full'>the license</a> or [our page](javascript:alert(1)).</p>
<iframe src="https://evil.example"></iframe>
[huggingface.co](https://phish.example/login) and <b>bold</b> &lt;b&gt;text&lt;/b&gt; for <your name>.
Old: [http page](http://plain.example/a)`;

const compact = (text: string) => text.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, '');

function answer(name: string, type: AccessField['type'], profile: AccessProfile): string | boolean {
  if (type === 'checkbox') return profile.accept_terms && /accept|agree/i.test(name);
  const own = profile.custom.find((row) => compact(row.label) === compact(name));
  if (own) return own.value;
  const known: Record<string, string> = {
    firstname: profile.first_name,
    lastname: profile.last_name,
    fullname: `${profile.first_name} ${profile.last_name}`.trim(),
    email: profile.email,
    dateofbirth: profile.date_of_birth,
    country: profile.country,
    affiliation: profile.affiliation,
    jobtitle: profile.job_title,
    intendeduse: profile.intended_use,
  };
  return known[compact(name)] ?? '';
}

const options = (...labels: string[]) => labels.map((label) => ({ label, value: compact(label) }));
/** Two options have the same value, and it has spaces around it. */
const TWINS = [{ label: 'Research', value: ' research ' }, { label: 'Science', value: ' research ' }, { label: 'Other', value: 'other' }];
const FORM: [string, AccessField['type'], AccessField['options']?][] = [
  ['First Name', 'text'],
  ['Last Name', 'text'],
  ['Date of birth', 'date_picker'],
  ['Country', 'country'],
  ['Affiliation', 'text'],
  ['Phone', 'text'],
  ['Intended use', 'text'],
  ['I want to use this model for', 'select', options('Research', 'Education', 'Other')],
  ['By clicking Submit below I accept the terms of the license and acknowledge that the information I provide will be collected, stored, processed and shared in accordance with the privacy policy', 'checkbox'],
];

type Form = Pick<Access, 'heading' | 'prompt' | 'description' | 'button' | 'fields'>;

/** `version` counts the changes that the authors made. */
export function formFor(scenario: string, profile: AccessProfile, version = 1): Form & Pick<Access, 'form_id'> {
  const form = formOf(scenario, profile);
  if (version > 1) {
    form.prompt = `## Version ${version} of the terms\n\nThese terms are new.\n\n${form.prompt ?? ''}`;
    // Only the terms are new: the form is complete as it is.
    if (scenario !== 'access-nothing' && scenario !== 'access-terms') {
      form.fields = [
        ...form.fields.filter((field) => field.name !== 'Phone'),
        { name: `Reason ${version}`, type: 'text', options: [], value: '' },
      ];
    }
  }
  return { ...form, form_id: `form-${scenario}-${version}` };
}

function formOf(scenario: string, profile: AccessProfile): Form {
  if (scenario === 'access-nothing') return { heading: null, prompt: null, description: null, button: null, fields: [] };
  const many = Array.from({ length: 12 }, (_, i): [string, AccessField['type']] => [`Extra question number ${i + 1} that the authors want you to answer`, i % 3 ? 'text' : 'checkbox']);
  const form = scenario === 'access-ready' || scenario === 'access-terms' ? FORM.filter(([name]) => !/birth|for$/.test(name)) : scenario === 'access-many' ? [...FORM, ...many] : FORM;
  return {
    heading: scenario === 'access-evil' ? '<b>Agree</b> <script>window.hacked = 1</script>' : 'You must share your details to use Solstice',
    prompt: scenario === 'access-evil' ? EVIL : scenario === 'access-long' || scenario === 'access-many' ? LONG : LICENSE,
    description: scenario === 'access-evil' ? null : 'The information you give is used to check who uses this model.',
    button: scenario === 'access-evil' ? '<i>Submit</i>' : scenario === 'access-auto' ? null : 'Submit',
    fields: form.map(([name, type, choices]) => ({ name, type, options: choices && scenario === 'access-twins' ? TWINS : (choices ?? []), value: answer(name, type, profile) })),
  };
}
