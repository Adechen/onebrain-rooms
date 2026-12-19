// Run with: pnpm exec tsx src/lib/projectSessions.test.ts
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { sessionsToList } from './projectSessions';

const sessions = [
  { id: 'new-group', project_id: null },
  { id: 'mine', project_id: 'p1' },
  { id: 'other', project_id: 'p2' },
];
const ids = (projectId: string) => sessionsToList(sessions, projectId).map(({ id }) => id);

// A group just created stays in the list, in the order the server gave.
assert.deepEqual(ids('p1'), ['new-group', 'mine']);
// Without a project, only the chats that have none.
assert.deepEqual(ids(''), ['new-group']);

// Both lists ask for every chat: asking for one project's leaves new groups out.
const context = readFileSync(new URL('../context/WorkspaceContext.tsx', import.meta.url), 'utf8');
assert.ok(context.includes("sessionsToList(await chatSessionsApi.list('active'), projectId)"));
assert.ok(context.includes("sessionsToList(await chatSessionsApi.list('archived'), projectId)"));

console.log('Project sessions tests passed.');
