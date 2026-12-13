import assert from 'node:assert/strict';

const { routedToFromMeta } = await import('./mappers');

// An unmentioned message routed automatically names its real recipient.
assert.deepEqual(routedToFromMeta({ mention_statuses: { codex: 'completed' } }), ['codex']);
assert.equal(routedToFromMeta({ mention_statuses: {} }), undefined);
assert.equal(routedToFromMeta({}), undefined);
assert.equal(routedToFromMeta(undefined), undefined);

console.log('routedTo: PASS');
