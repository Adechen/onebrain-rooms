import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';

import { BUNDLE_ID, identitiesNamed, signingSteps } from './sign-local-app.mjs';
import { builtAppPath, signsLocally } from './tauri.mjs';

const A = 'A'.repeat(40);
const B = 'B'.repeat(40);

test('finds the certificate by its exact name, though macOS does not trust it', () => {
  const output = [
    'Policy: Code Signing',
    '  Matching identities',
    `  1) ${A} "OneBrain Local" (CSSMERR_TP_NOT_TRUSTED)`,
    `  2) ${B} "OneBrain Local 2"`,
    '     2 identities found',
    '',
    '  Valid identities only',
    `  1) ${A} "OneBrain Local"`,
    '     1 valid identities found',
  ].join('\n');
  assert.deepEqual(identitiesNamed(output), [A]);
  assert.deepEqual(identitiesNamed('     0 identities found'), []);
});

test('signs the programs inside before the app', () => {
  assert.deepEqual(signingSteps('/x/OneBrain.app', ['OneBrain', 'server'], 'OneBrain'), [
    { target: '/x/OneBrain.app/Contents/MacOS/server', identifier: `${BUNDLE_ID}.server` },
    { target: '/x/OneBrain.app', identifier: BUNDLE_ID },
  ]);
});

test('uses the bundle id of the app', () => {
  const config = JSON.parse(readFileSync(new URL('../../src-tauri/tauri.conf.json', import.meta.url), 'utf8'));
  assert.equal(config.tauri.bundle.identifier, BUNDLE_ID);
});

test('knows where a build leaves the app', () => {
  assert.equal(
    builtAppPath(['build', '--bundles', 'app'], 'OneBrain'),
    'src-tauri/target/release/bundle/macos/OneBrain.app',
  );
  assert.equal(
    builtAppPath(['build', '--debug', '--target', 'x86_64-apple-darwin'], 'OneBrain'),
    'src-tauri/target/x86_64-apple-darwin/debug/bundle/macos/OneBrain.app',
  );
});

test('leaves other commands, systems and Apple-signed releases alone', () => {
  assert.equal(signsLocally(['build', '--bundles', 'app'], 'darwin', {}), true);
  assert.equal(signsLocally(['dev'], 'darwin', {}), false);
  assert.equal(signsLocally(['build'], 'linux', {}), false);
  assert.equal(signsLocally(['build'], 'darwin', { APPLE_SIGNING_IDENTITY: 'x' }), false);
});
