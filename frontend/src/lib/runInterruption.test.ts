// Run with: pnpm exec tsx src/lib/runInterruption.test.ts
import assert from 'node:assert/strict';
import { interruptionFromMeta, latestMessageIdBySender } from './runInterruption';

assert.equal(interruptionFromMeta(undefined), undefined);
assert.equal(interruptionFromMeta({ run_id: 'r' }), undefined);
assert.equal(interruptionFromMeta({ i18n: { key: 'agent.stopped', params: {} } }), 'stopped');
assert.equal(
  interruptionFromMeta({
    error: { content: 'Executor timed out after 2400s without session activity' },
  }),
  'timeout',
);
assert.equal(
  interruptionFromMeta({ error: { content: 'x', error_type: { type: 'quota_exceeded' } } }),
  'quota',
);
assert.equal(
  interruptionFromMeta({ error: { content: 'x', error_type: { type: 'rate_limit_exceeded' } } }),
  'rate_limit',
);
assert.equal(
  interruptionFromMeta({ error: { content: 'boom', error_type: { type: 'other' } } }),
  'failed',
);
assert.equal(interruptionFromMeta({ error: { content: 'process exited 1' } }), 'failed');

const latest = latestMessageIdBySender([
  { id: '1', sender: '@codex', isAgent: true },
  { id: '2', sender: 'You' },
  { id: '3', sender: '@claude', isAgent: true },
  { id: '4', sender: '@codex', isAgent: true },
]);
assert.equal(latest.get('@codex'), '4');
assert.equal(latest.get('@claude'), '3');
assert.equal(latest.has('You'), false);

console.log('runInterruption tests passed');
