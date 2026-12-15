import assert from 'node:assert/strict';
import {
  earlierStartId,
  renderWindowInitial,
  renderWindowStart,
  startIdRevealing,
} from './renderWindow';

const ids = Array.from({ length: 100 }, (_, index) => `m${index}`);

// Unpinned: the latest `initial` messages; a short chat renders all of them.
assert.equal(renderWindowStart(ids, null, 40), 60);
assert.equal(renderWindowStart(ids.slice(0, 10), null, 40), 0);
assert.equal(renderWindowStart([], null, 40), 0);

// Pinned: new messages extend the window instead of sliding it.
assert.equal(renderWindowStart([...ids, 'm100', 'm101'], 'm60', 40), 60);
// A pin that is gone falls back to the latest messages.
assert.equal(renderWindowStart(ids, 'gone', 40), 60);

// Scrolling up adds a step, stopping at the first message.
assert.equal(earlierStartId(ids, 60, 40), 'm20');
assert.equal(earlierStartId(ids, 20, 40), 'm0');
assert.equal(earlierStartId(ids, 0, 40), null);

// Jumping to an earlier message pins a little above it.
assert.equal(startIdRevealing(ids, 60, 'm30', 5), 'm25');
assert.equal(startIdRevealing(ids, 60, 'm2', 5), 'm0');
assert.equal(startIdRevealing(ids, 60, 'm70', 5), null);
assert.equal(startIdRevealing(ids, 60, 'missing', 5), null);

// The round view renders a long round from its question.
assert.equal(renderWindowStart(ids, null, renderWindowInitial(true, ids.length)), 0);
assert.equal(
  renderWindowStart(ids, null, renderWindowInitial(false, ids.length)),
  ids.length - 40,
);

console.log('renderWindow tests passed');
