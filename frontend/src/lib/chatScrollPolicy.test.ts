import assert from 'node:assert/strict';
import {
  readerIsScrolling,
  shouldShowEarlierAutomatically,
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

const nearTop = { scrollTop: 100, viewHeight: 600, jumpUntil: 0 };
// Earlier messages join once the scroll has rested, near the top.
assert.equal(
  shouldShowEarlierAutomatically({ now, lastUserScrollAt: now - 300, pointerHeld: false, ...nearTop }),
  true,
);
// Within a screen of the top counts as near.
assert.equal(
  shouldShowEarlierAutomatically({
    now, lastUserScrollAt: now - 300, pointerHeld: false, ...nearTop, scrollTop: 550,
  }),
  true,
);
// Not while still scrolling, nor with the scrollbar held.
assert.equal(
  shouldShowEarlierAutomatically({ now, lastUserScrollAt: now - 50, pointerHeld: false, ...nearTop }),
  false,
);
assert.equal(
  shouldShowEarlierAutomatically({ now, lastUserScrollAt: now - 300, pointerHeld: true, ...nearTop }),
  false,
);
// Not without a recent scroll: a chat just opened or switched to.
assert.equal(
  shouldShowEarlierAutomatically({ now, lastUserScrollAt: 0, pointerHeld: false, ...nearTop }),
  false,
);
// Not while a jump to a message scrolls.
assert.equal(
  shouldShowEarlierAutomatically({
    now, lastUserScrollAt: now - 300, pointerHeld: false, ...nearTop, jumpUntil: now + 500,
  }),
  false,
);
// Far from the top: nothing to add yet.
assert.equal(
  shouldShowEarlierAutomatically({
    now, lastUserScrollAt: now - 300, pointerHeld: false, ...nearTop, scrollTop: 5_000,
  }),
  false,
);

console.log('chatScrollPolicy tests passed');
