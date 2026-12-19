import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { runInNewContext } from 'node:vm';
import { setThemeColor } from './themeColor';

const boot = readFileSync(new URL('../../public/boot.js', import.meta.url), 'utf8');

/** Runs boot.js for a saved theme; returns the page color and the status bar color. */
const bootWith = (preference: string | null, systemDark: boolean) => {
  const meta = { content: '', setAttribute: (_: string, value: string) => { meta.content = value; } };
  const html = { lang: '', style: { backgroundColor: '', colorScheme: '' } };
  const document = {
    documentElement: html,
    body: { dataset: {} },
    querySelector: (selector: string) => (selector === 'meta[name="theme-color"]' ? meta : null),
  };
  runInNewContext(boot, {
    document,
    window: { matchMedia: () => ({ matches: systemDark }) },
    localStorage: { getItem: (key: string) => (key === 'openteams-theme-preference' ? preference : null) },
  });
  return { page: html.style.backgroundColor, bar: meta.content, document, meta };
};

for (const [preference, systemDark, expected] of [
  ['dark', false, '#161514'],
  ['system', true, '#161514'],
  ['system', false, '#fbfaf7'],
  [null, true, '#fbfaf7'],
] as const) {
  const { page, bar } = bootWith(preference, systemDark);
  assert.equal(bar, expected);
  assert.equal(bar, page);
}

// A theme switch after boot replaces the color.
const { document, meta } = bootWith('dark', false);
(globalThis as { document?: unknown }).document = document;
setThemeColor('#fbfaf7');
assert.equal(meta.content, '#fbfaf7');

console.log('themeColor tests passed');
