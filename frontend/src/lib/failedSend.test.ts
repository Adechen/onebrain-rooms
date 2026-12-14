import assert from 'node:assert/strict';
import { failedSendOutcome, stableClientMessageId } from './failedSend';

const id = 'msg-user-1';

// The answer was lost but the stream already brought the saved message.
assert.equal(
  failedSendOutcome([{ id: 'server-9', clientMessageId: id }, { id }], id, {}),
  'arrived',
);
// Only the optimistic copy: a composer send stays as "Not sent".
assert.equal(failedSendOutcome([{ id, clientMessageId: id }], id, {}), 'keep');
// A send its button tracks is dropped, so only that button can send it again.
assert.equal(failedSendOutcome([{ id }], id, { onSettled: () => {} }), 'drop');
// ...unless it was saved after all.
assert.equal(
  failedSendOutcome([{ id: 'server-9', clientMessageId: id }], id, { onSettled: () => {} }),
  'arrived',
);

// One key per held reply or interrupted message, the same on every press.
assert.equal(stableClientMessageId('handoff', 'abc'), 'msg-user-handoff-abc');
assert.equal(stableClientMessageId('handoff', 'abc'), stableClientMessageId('handoff', 'abc'));
assert.notEqual(stableClientMessageId('handoff', 'abc'), stableClientMessageId('resume', 'abc'));

console.log('Failed send tests passed');
