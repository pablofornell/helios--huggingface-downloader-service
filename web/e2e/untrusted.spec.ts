import { expect, test } from '@playwright/test';
import { labelKey, toAnswers, toRequest } from '../src/lib/access';
import { countries } from '../src/lib/countries';
import { readUntrusted, safeUrl, untrustedLine } from '../src/lib/untrusted';

const words = (text: string) => readUntrusted(text).map((block) => block.parts.map((part) => part.text).join(''));
const links = (text: string) => readUntrusted(text).flatMap((block) => block.parts.filter((part) => part.href));

test('only plain https addresses are safe', () => {
  for (const bad of [null, '', 'javascript:alert(1)', 'data:text/html,x', 'http://a.example', '//a.example', '/a', 'https://', 'https://user:pass@a.example', 'https://huggingface.co@evil.example/', ` java\nscript:x`, `https://a.example/${'x'.repeat(3000)}`]) {
    expect(safeUrl(bad), String(bad)).toBeNull();
  }
  expect(safeUrl(' https://a.example/x?y=1 ')?.href).toBe('https://a.example/x?y=1');
});

test('links: only https, and the real host is shown', () => {
  expect(links('[a](javascript:alert(1)) [b](data:x) [c](http://x.example) <a href="javascript:x">d</a> <a href=" JaVaScRiPt:x">e</a> <a href="vbscript:x">f</a>')).toEqual([]);
  expect(links('[https://good.example](https://evil.example/a)')).toEqual([{ text: 'https://good.example', href: 'https://evil.example/a', host: 'evil.example' }]);
  expect(links('[good.example.evil](https://good.example/a)')[0]!.host).toBe('good.example');
  expect(links('See https://a.example/x.')).toEqual([{ text: 'https://a.example/x', href: 'https://a.example/x' }]);
  expect(links('<https://a.example/y>')[0]!.href).toBe('https://a.example/y');
  expect(links('<a target="x" href="https://a.example/?a=1&amp;b=2">go</a>')).toEqual([{ text: 'go', href: 'https://a.example/?a=1&b=2', host: 'a.example' }]);
  // A letter that only looks like an "a" is shown as it is.
  expect(links('https://huggingfаce.co/x')[0]!.text).toMatch(/^https:\/\/xn--/);
  expect(words('[old](http://x.example/a)')).toEqual(['old (http://x.example/a)']);
});

test('a label cannot look like the host of another address', () => {
  expect(links('[a.example.evil.org](https://a.example)')[0]!.host).toBe('a.example');
  expect(links('[https://a.example.evil.org](https://a.example)')[0]!.host).toBe('a.example');
  expect(links('[https://a.example/x](https://a.example/y)')[0]!.host).toBeUndefined();
});

test('tags, comments and scripts are gone; unknown tags and entities are text', () => {
  expect(words('<p>One</p><div>Two<br>Three</div><!-- no --><script>alert(1)</script><style>x{}</style>')).toEqual(['One', 'Two\nThree']);
  expect(words('for <your name>, 1 < 2 > 0')).toEqual(['for <your name>, 1 < 2 > 0']);
  expect(words('&lt;script&gt;alert(1)&lt;/script&gt; &amp; &#65;&#x42;')).toEqual(['<script>alert(1)</script> & AB']);
  expect(words('<scr<script>ipt>x</script>')[0] ?? '').not.toContain('<script>');
  expect(words('a‮b​c')).toEqual(['abc']);
});

test('Markdown becomes headings, items and paragraphs', () => {
  const blocks = readUntrusted('# Title\n\nOne\ntwo  \nthree **bold** and _soft_ snake_case_name\n\n- first\n  more\n- second\n3) third\n\n---\n\n> quoted');
  expect(blocks.map((block) => [block.kind, block.marker ?? null, block.parts.map((part) => part.text).join('')])).toEqual([
    ['heading', null, 'Title'],
    ['text', null, 'One two\nthree bold and soft snake_case_name'],
    ['item', '•', 'first more'],
    ['item', '•', 'second'],
    ['item', '3)', 'third'],
    ['text', null, 'quoted'],
  ]);
  expect(untrustedLine('**A** <b>title</b>\n\nwith lines')).toBe('A title with lines');
  expect(untrustedLine(null)).toBe('');
});

test('a hostile text does not freeze the page', () => {
  const start = Date.now();
  for (const piece of ['<', '<!--', '<a href="', '[', '![', '[x](', '*', '**', '`', '_', '__', ' ', '\n', '<br>', '&#', '\\', '# ', '> ', 'https://', '<script', '-', '\t  ']) {
    readUntrusted(`x${piece.repeat(40_000)}x`);
  }
  expect(Date.now() - start).toBeLessThan(5000);
});

test('addresses with long ends of punctuation do not freeze the page', () => {
  const start = Date.now();
  for (const mark of ['.', ')', '_', "'", '!,']) {
    const text = `https://${mark.repeat(1900 / mark.length)}x `.repeat(1000);
    readUntrusted(text);
    readUntrusted(`https://a.example/${mark.repeat(1900 / mark.length)}x `.repeat(1000));
  }
  expect(Date.now() - start).toBeLessThan(5000);
  expect(readUntrusted('See https://a.example/x_.)!').at(0)!.parts.map((part) => part.text)).toEqual(['See ', 'https://a.example/x', '_.)!']);
  expect(words('https://...')).toEqual(['https://...']);
});

test('an answer that its control cannot show is not sent unseen', () => {
  const field = (name: string, type: string, value: string | boolean, options: string[] = []) => ({ name, type, value, options: options.map((o) => ({ label: o, value: o })) });
  const answers = toAnswers([
    field('a', 'select', 'gone', ['here']),
    field('b', 'country', 'Spain'),
    field('c', 'date_picker', '31/01/1990'),
    field('d', 'checkbox', 'yes'),
    field('e', 'new_type', 'text'),
  ]);
  expect(answers.map((answer) => answer.value)).toEqual(['', '', '', false, 'text']);
  expect(Object.keys(toRequest(toAnswers([field('__proto__', 'text', 'x')])))).toEqual(['__proto__']);
});

test('text is trimmed, but the value of an option is sent as it is', () => {
  const answers = toAnswers([
    { name: 'a', type: 'select', value: ' yes ', options: [{ label: 'Yes', value: ' yes ' }] },
    { name: 'b', type: 'text', value: ' text ', options: [] },
    { name: 'c', type: 'new_type', value: ' more ', options: [] },
    { name: 'd', type: 'checkbox', value: true, options: [] },
  ]);
  expect(toRequest(answers)).toEqual({ a: ' yes ', b: 'text', c: 'more', d: true });
});

test('a new form unticks all boxes, also those of the profile', () => {
  const box = { name: 'a', type: 'checkbox', value: true, options: [] };
  const first = toAnswers([box]);
  expect(first[0]!.value).toBe(true);
  expect(toAnswers([box], first)[0]!.value).toBe(true);
  const second = toAnswers([box, { ...box, name: 'new' }], first, false);
  expect(second.map((answer) => answer.value)).toEqual([false, false]);
  expect(toAnswers([box, { ...box, name: 'new' }], second).map((answer) => answer.value)).toEqual([false, false]);
});

test('labels are compared without case and punctuation, in all languages', () => {
  expect(labelKey('E-Mail:')).toBe(labelKey('email'));
  expect(labelKey('País')).toBe('país');
  expect(labelKey('国家?')).toBe('国家');
  expect(labelKey('?')).not.toBe(labelKey('!'));
});

test('249 countries with names', () => {
  expect(countries).toHaveLength(249);
  expect(new Set(countries.map((country) => country.code)).size).toBe(249);
  expect(countries.filter((country) => country.name === country.code)).toEqual([]);
});
