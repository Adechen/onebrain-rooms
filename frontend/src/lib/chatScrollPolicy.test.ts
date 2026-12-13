import assert from 'node:assert/strict';
import {
  checkShowEarlier,
  lastUserScrollAfterRelease,
  readerIsScrolling,
  waitBeforeMovingView,
} from './chatScrollPolicy';

const now = 10_000;

// A message arriving while the reader scrolls: following waits.
assert.equal(readerIsScrolling({ now, lastUserScrollAt: now - 50, pointerHeld: false }), true);
assert.equal(waitBeforeMovingView({ now, lastUserScrollAt: now - 50, pointerHeld: false }), 150);
// ...and catches up once they have stopped.
assert.equal(readerIsScrolling({ now, lastUserScrollAt: now - 250, pointerHeld: false }), false);
assert.equal(waitBeforeMovingView({ now, lastUserScrollAt: now - 250, pointerHeld: false }), 0);

// Dragging the scrollbar: held for any time counts as scrolling.
assert.equal(readerIsScrolling({ now, lastUserScrollAt: now - 5_000, pointerHeld: true }), true);
assert.equal(waitBeforeMovingView({ now, lastUserScrollAt: now - 5_000, pointerHeld: true }), 200);

const nearTop = { scrollTop: 100, viewHeight: 600, jumpUntil: 0, pointerHeld: false };
const check = (lastUserScrollAt: number, extra: object = {}) =>
  checkShowEarlier({ now, lastUserScrollAt, ...nearTop, ...extra });

// Earlier messages join once the scroll has rested, near the top.
assert.equal(check(now - 300), 'show');
assert.equal(check(now - 150), 'show');
// Within a screen of the top counts as near.
assert.equal(check(now - 300, { scrollTop: 550 }), 'show');
// The last wheel event came 5 ms after the last scroll event: when the
// check runs only 145 ms have passed, so it checks again 5 ms later.
assert.deepEqual(check(now - 145), { retryInMs: 5 });
// A long momentum or touch flick still counts (no upper time limit).
assert.equal(check(now - 2_150), 'show');
assert.equal(check(now - 60_000), 'show');
// The scrollbar held: check again later instead of giving up.
assert.deepEqual(check(now - 5_000, { pointerHeld: true }), { retryInMs: 150 });
// No scroll by the reader in this view: a chat just opened or switched to.
assert.equal(check(0), 'no');
// Not while a jump to a message scrolls.
assert.equal(check(now - 300, { jumpUntil: now + 500 }), 'no');
// Far from the top: nothing to add yet.
assert.equal(check(now - 300, { scrollTop: 5_000 }), 'no');

// Letting go of the pointer: a drag that scrolled ends now...
assert.equal(
  lastUserScrollAfterRelease({ now, lastUserScrollAt: 0, scrolledWhileHeld: true }),
  now,
);
// ...a plain click near the top leaves the view as it was, so nothing is added.
assert.equal(
  lastUserScrollAfterRelease({ now, lastUserScrollAt: 0, scrolledWhileHeld: false }),
  0,
);
assert.equal(check(lastUserScrollAfterRelease({ now, lastUserScrollAt: 0, scrolledWhileHeld: false })), 'no');

console.log('chatScrollPolicy tests passed');
