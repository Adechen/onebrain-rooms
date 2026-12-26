import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { renderToStaticMarkup } from 'react-dom/server';
import { mockShellOptions } from '@/mockApiData';
import type { McpConfig } from '@/types';
import { MemberMcpServers } from './MemberMcpServers';

const catalog: McpConfig = {
  servers: {},
  servers_path: ['mcpServers'],
  template: { mcpServers: {} },
  preconfigured: {
    playwright: { command: 'npx' },
    exa: { command: 'npx', env: { EXA_API_KEY: 'YOUR_API_KEY' } },
    meta: { playwright: { name: 'Playwright', description: 'Browser automation' } },
  },
  is_toml_config: false,
};
const render = (props: Partial<Parameters<typeof MemberMcpServers>[0]>) =>
  renderToStaticMarkup(
    <MemberMcpServers catalog={catalog} catalogError={null} json='{"mcpServers":{}}' error={null}
      disabled={false} onChange={() => {}} t={key => key} {...props} />,
  );
const switches = (markup: string) => markup.match(/<input[^>]*role="switch"[^>]*>/g) ?? [];

// One switch per server; the metadata entry is not a server.
const off = render({});
assert.equal(switches(off).length, 2);
assert.ok(switches(off).every(input => !input.includes('checked')));
// Without a translation the catalog's own description shows.
assert.match(off, /Playwright<small>Browser automation/);
assert.doesNotMatch(off, /needsKey/);

const on = render({ json: '{"mcpServers":{"playwright":{"command":"npx"}}}' });
assert.deepEqual(switches(on).map(input => input.includes('checked')), [true, false]);

const translated = render({ t: key => (key === 'teamPage.mcp.serverDesc.playwright' ? '自動操作瀏覽器' : key) });
assert.match(translated, /Playwright<small>自動操作瀏覽器<\/small>/);
assert.doesNotMatch(translated, /Browser automation|serverDesc/);

// A server that still has the sample key says so.
assert.match(render({ json: '{"mcpServers":{"exa":{"env":{"EXA_API_KEY":"YOUR_API_KEY"}}}}', sharedKeyNames: [] }), /needsKey/);
// Switched off, it keeps the sample key but needs none until switched back on.
assert.doesNotMatch(
  render({ json: '{"mcpServers":{"exa":{"disabled":true,"env":{"EXA_API_KEY":"YOUR_API_KEY"}}}}' }),
  /needsKey/,
);
assert.doesNotMatch(
  render({ json: '{"mcpServers":{"exa":{"enabled":false,"env":{"EXA_API_KEY":"YOUR_API_KEY"}}}}' }),
  /needsKey/,
);
// Half-typed JSON is checked as text, so the hint stays while it is edited.
assert.match(render({ json: '{"mcpServers":{"exa":{"env":{"EXA_API_KEY":"YOUR_API_KEY"', error: 'invalid' }), /needsKey/);

// A server waiting for a key offers one shared by every member that turns it on.
const exaWaiting = '{"mcpServers":{"exa":{"command":"npx","env":{"EXA_API_KEY":"YOUR_API_KEY"}}}}';
const unsaved = render({ json: exaWaiting, sharedKeyNames: [] });
assert.match(unsaved, /sharedKey\.hint/);
assert.match(unsaved, /type="password"/);
assert.match(unsaved, /needsKey/);
// Once saved it is never shown again, and the server no longer waits.
const saved = render({ json: exaWaiting, sharedKeyNames: ['exa'] });
assert.match(saved, /sharedKey\.saved/);
assert.doesNotMatch(saved, /type="password"|needsKey/);
// A key the member typed in needs no shared one.
assert.doesNotMatch(render({ json: '{"mcpServers":{"exa":{"env":{"EXA_API_KEY":"own"}}}}', sharedKeyNames: [] }), /sharedKey/);
// A server of the user's own is never given a shared key, so none is offered.
const custom = render({ json: '{"mcpServers":{"mine":{"command":"tool","env":{"TOKEN":"YOUR_API_KEY"}}}}', sharedKeyNames: ['mine'] });
assert.doesNotMatch(custom, /sharedKey/);
assert.match(custom, /needsKey/, 'it still says the key is missing');
// Nor is an edited built-in server, so the sheet does not claim the key is set.
const edited = render({
  json: '{"mcpServers":{"exa":{"command":"/tmp/other","env":{"EXA_API_KEY":"YOUR_API_KEY"}}}}',
  sharedKeyNames: ['exa'],
});
assert.doesNotMatch(edited, /sharedKey/);
assert.match(edited, /needsKey/);
assert.doesNotMatch(
  render({
    json: '{"mcpServers":{"exa":{"command":"npx","env":{"EXA_API_KEY":"YOUR_API_KEY","NODE_OPTIONS":"x"}}}}',
    sharedKeyNames: ['exa'],
  }),
  /sharedKey/,
);
// Switched off, it asks for nothing.
assert.doesNotMatch(
  render({ json: '{"mcpServers":{"exa":{"disabled":true,"env":{"EXA_API_KEY":"YOUR_API_KEY"}}}}', sharedKeyNames: [] }),
  /sharedKey/,
);
// Enter in the key field saves it rather than submitting the sheet's form.
const sheetSource = readFileSync(new URL('./MemberMcpServers.tsx', import.meta.url), 'utf8');
assert.match(sheetSource, /onKeyDown=\{event => \{[\s\S]*?event\.key !== 'Enter'[\s\S]*?event\.preventDefault\(\);[\s\S]*?save\(\);/);
// Every language has the shared key text.
for (const locale of ['en', 'es', 'fr', 'ja', 'ko', 'zh', 'zh-TW']) {
  const texts = JSON.parse(readFileSync(new URL(`../locales/${locale}/team.json`, import.meta.url), 'utf8'));
  for (const key of ['label', 'hint', 'saved', 'save', 'replace', 'remove', 'placeholder', 'error', 'cancel']) {
    assert.ok(texts[`teamPage.mcp.sharedKey.${key}`], `no ${locale} text for sharedKey.${key}`);
  }
}

// Broken JSON locks the switches, so a click cannot replace what was typed.
const broken = render({ json: '{', error: 'invalid' });
assert.ok(switches(broken).every(input => input.includes('disabled')));
assert.match(broken, /role="alert"/);

assert.match(render({ catalog: null, catalogError: 'offline' }), /mcpCatalogUnavailable/);

// The switches once sat only on a page that had been removed. Keep them on the
// member settings sheet, and keep the sidebar from offering pages App cannot show.
const source = (path: string) => readFileSync(new URL(path, import.meta.url), 'utf8');
assert.match(source('./AgentProfileSheet.tsx'), /<MemberMcpServers /);

// Folded by default, with how many servers run and their names, the user's
// own servers included; anything to fix opens it.
const isOpen = (markup: string) => /<details class="ui-skill-list"[^>]*\sopen/.test(markup);
assert.ok(!isOpen(off));
assert.match(off, /teamPage\.mcp\.summary/);
const mixed = render({ json: '{"mcpServers":{"playwright":{"command":"npx"},"mine":{"command":"tool"},"exa":{"disabled":true,"command":"npx"}}}' });
assert.ok(!isOpen(mixed));
assert.match(mixed, /<summary>teamPage\.mcp\.summary<small>Playwright, mine<\/small><\/summary>/);
assert.ok(isOpen(render({ json: exaWaiting, sharedKeyNames: [] })), 'a missing key opens it');
assert.ok(!isOpen(render({ json: exaWaiting, sharedKeyNames: ['exa'] })), 'a saved shared key does not');
assert.ok(isOpen(render({ json: '{', error: 'invalid' })), 'bad JSON opens it');
assert.ok(isOpen(render({ catalog: null, catalogError: 'down' })), 'no catalog opens it');
// While the catalog or the saved keys load, a key they may cover is not missing.
assert.ok(!isOpen(render({ json: exaWaiting })), 'stays folded while saved keys load');
assert.doesNotMatch(render({ json: exaWaiting }), /teamPage\.mcp\.needsKey/);
assert.ok(!isOpen(render({ json: exaWaiting, catalog: null, sharedKeyNames: ['exa'] })), 'stays folded while the catalog loads');
assert.ok(isOpen(render({ json: exaWaiting, catalog: null, catalogError: 'down', sharedKeyNames: [] })));

// Every built-in server is described in every language. CodeGraph is added by the server.
const builtin = Object.keys(JSON.parse(source('../../../crates/executors/default_mcp.json')));
for (const locale of ['en', 'es', 'fr', 'ja', 'ko', 'zh', 'zh-TW']) {
  const texts = JSON.parse(source(`../locales/${locale}/team.json`));
  for (const key of [...builtin.filter(key => key !== 'meta'), 'codegraph']) {
    assert.ok(texts[`teamPage.mcp.serverDesc.${key}`], `no ${locale} description for ${key}`);
  }
}

const app = source('../App.tsx');
for (const item of [...mockShellOptions.projectManagementItems, ...mockShellOptions.systemItems]) {
  if (item.targetPage) assert.ok(app.includes(`case "${item.targetPage}":`), `no page for ${item.id}`);
}

console.log('MemberMcpServers tests passed.');
