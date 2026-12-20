// Run with: pnpm exec tsx src/lib/stalledRuns.test.ts
import assert from 'node:assert/strict';
import { stalledRuns, stalledWorkflows } from './stalledRuns';

const target = { sessionAgentId: 'a', runId: 'r1', name: 'claude' };
const item = { id: 'i1', kind: 'chat_agent_stalled', source_id: 'r1', title: 'silent', body: null };

assert.deepEqual(stalledRuns([item], [target]), [{ ...target, itemId: 'i1', title: 'silent', body: null }]);
// One notice per run, the newest (the API lists newest first).
assert.deepEqual(stalledRuns([{ ...item, id: 'i2' }, item], [target]).map(({ itemId }) => itemId), ['i2']);
// Not for a run that ended, nor for another kind of notice about the run.
assert.deepEqual(stalledRuns([item], []), []);
assert.deepEqual(stalledRuns([{ ...item, kind: 'chat_agent_failed' }], [target]), []);

const stepItem = { ...item, session_id: 's1', source_type: 'workflow_step_stall', source_id: 'step' };
const planItem = { ...stepItem, id: 'i3', source_type: 'workflow_plan_stall', source_id: 'r3' };
assert.deepEqual(stalledWorkflows([stepItem, planItem], 's1'), [
  { itemId: 'i1', title: 'silent', body: null, stepId: 'step' },
  { itemId: 'i3', title: 'silent', body: null, stepId: null },
]);
// Not in another chat, nor for a run of the chat itself.
assert.deepEqual(stalledWorkflows([stepItem], 's2'), []);
assert.deepEqual(stalledWorkflows([{ ...stepItem, source_type: 'chat_run_stall' }], 's1'), []);
// Nor is a workflow's reminder one about a chat run.
assert.deepEqual(stalledRuns([stepItem, planItem], [target]), []);

console.log('stalledRuns tests passed');
