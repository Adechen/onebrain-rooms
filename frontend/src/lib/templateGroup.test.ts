import assert from 'node:assert/strict';
import { defaultTemplateRunners } from './templateGroup';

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

console.log('templateGroup tests passed');
