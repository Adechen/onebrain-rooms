import assert from 'node:assert/strict';

const { routedToFromMeta, handoffHeldFromMeta } = await import('./mappers');

// An unmentioned message routed automatically names its real recipient.
assert.deepEqual(routedToFromMeta({ mention_statuses: { codex: 'completed' } }), ['codex']);
assert.equal(routedToFromMeta({ mention_statuses: {} }), undefined);
assert.equal(routedToFromMeta({}), undefined);
assert.equal(routedToFromMeta(undefined), undefined);

// Held agent handoffs expose the held reason and recipient handle.
assert.deepEqual(
  handoffHeldFromMeta({
    handoff_held: { reason: 'user_message_during_run', target: '@codex', user_messages: 2 },
  }),
  { reason: 'user_message_during_run', target: 'codex', userMessages: 2 },
);
assert.deepEqual(
  handoffHeldFromMeta(
    {
      handoff_held: { reason: 'user_message_during_run', user_messages: 1 },
      protocol_send: { to: 'codex' },
    },
    [],
  ),
  { reason: 'user_message_during_run', target: 'codex', userMessages: 1 },
);
assert.deepEqual(
  handoffHeldFromMeta(
    { handoff_held: { reason: 'user_message_during_run' } },
    ['codex'],
  ),
  { reason: 'user_message_during_run', target: 'codex', userMessages: undefined },
);
assert.equal(handoffHeldFromMeta({}), undefined);

console.log('routedTo: PASS');
