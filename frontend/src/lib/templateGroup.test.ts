import assert from 'node:assert/strict';
import { activeTemplateMembers, defaultTemplateRunners, sameRunners } from './templateGroup';

const members = [
  { id: 'host', runner_type: 'CLAUDE_CODE' },
  { id: 'manager', runner_type: 'GEMINI' },
  { id: 'free', runner_type: null },
];

assert.deepEqual(
  defaultTemplateRunners(members, [
    { runner: 'CODEX', ready: true },
    { runner: 'CLAUDE_CODE', ready: true },
    { runner: 'GEMINI', ready: false },
  ]),
  { host: 'CLAUDE_CODE', manager: 'CODEX', free: 'CODEX' },
  'a member whose AI is not signed in moves to the first ready one',
);

assert.deepEqual(
  defaultTemplateRunners(members, [{ runner: 'GEMINI', ready: false }]),
  {},
  'no ready AI leaves every member out',
);

const runtimes = [
  { runner: 'CODEX', ready: true },
  { runner: 'CLAUDE_CODE', ready: true },
];

assert.deepEqual(
  defaultTemplateRunners(members, runtimes, { host: 'CODEX', manager: 'GEMINI' }),
  { host: 'CODEX', manager: 'CODEX', free: 'CODEX' },
  'a choice already made is kept while its AI is ready, and filled in otherwise',
);

const withDisabled: { id: string; runner_type: string | null; enabled?: boolean }[] = [...members, { id: 'off', runner_type: 'CODEX', enabled: false }];
assert.deepEqual(
  Object.keys(defaultTemplateRunners(withDisabled, runtimes)),
  ['host', 'manager', 'free'],
  'disabled members get no AI',
);
assert.deepEqual(activeTemplateMembers(withDisabled).map(member => member.id), ['host', 'manager', 'free']);

assert.equal(sameRunners({ a: 'X', b: 'Y' }, { b: 'Y', a: 'X' }), true);
assert.equal(sameRunners({ a: 'X' }, { a: 'X', b: 'Y' }), false);

console.log('templateGroup tests passed');
