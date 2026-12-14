import assert from 'node:assert/strict';
import { handoffReleaseView } from './handoffRelease';

const members = ['@claude', '@antigravity'];

// Held, then passed on by hand.
assert.deepEqual(handoffReleaseView('antigravity', undefined, members), {
  paused: true,
  note: 'held',
  canRelease: true,
});
assert.deepEqual(handoffReleaseView('antigravity', 'pending', members), {
  paused: true,
  note: 'pending',
  canRelease: false,
});
assert.deepEqual(handoffReleaseView('@Antigravity', 'sent', members), {
  paused: false,
  note: 'sent',
  canRelease: false,
});

// Held, the target leaves, then a release is tried or restored on reload:
// nobody got it, so it never reads as handed over and is not offered.
for (const release of [undefined, 'sent'] as const) {
  assert.deepEqual(handoffReleaseView('antigravity', release, ['@claude']), {
    paused: true,
    note: 'gone',
    canRelease: false,
  });
}

// Members not loaded yet: no button until it is known the target is there.
assert.equal(handoffReleaseView('antigravity', undefined, []).canRelease, false);
assert.equal(handoffReleaseView(undefined, undefined, members).note, 'unknown');

console.log('Handoff release view tests passed');
