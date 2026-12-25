import assert from 'node:assert/strict';
import type { ChatTeamPreset } from '../../../shared/types';
import { activeTemplateMembers, copyAsCustomTemplate, defaultTemplateRunners, sameRunners } from './templateGroup';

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

let next = 0;
const builtin = {
  id: 'report_rehearsal_team',
  name: '報告預演團隊',
  is_builtin: true,
  enabled: false,
  lead_member_id: 'host',
  members: [
    { id: 'host', name: 'host', is_builtin: true },
    { id: 'boss', name: 'boss', is_builtin: true },
  ],
} as unknown as ChatTeamPreset;
const copy = copyAsCustomTemplate(builtin, '（副本）', () => `id${++next}`);
assert.equal(copy.name, '報告預演團隊（副本）');
assert.equal(copy.is_builtin, false);
assert.equal(copy.enabled, true);
assert.notEqual(copy.id, builtin.id);
assert.ok(copy.members.every(member => !member.is_builtin && member.id.startsWith('id')));
assert.equal(
  copy.members.find(member => member.id === copy.lead_member_id)?.name,
  'host',
  'the lead stays on the same member',
);
assert.equal(builtin.members[0].id, 'host', 'the original is left alone');

console.log('templateGroup tests passed');
