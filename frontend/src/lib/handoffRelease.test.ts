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

// A delivered release stays handed over after the target leaves.
assert.deepEqual(handoffReleaseView('antigravity', 'sent', ['@claude']), {
  paused: false,
  note: 'sent',
  canRelease: false,
});

// Held, the target leaves: nothing is offered. The server refuses a release
// to a missing member, so no release is saved, and when the target rejoins
// the handoff is still held and can be passed on.
assert.deepEqual(handoffReleaseView('antigravity', undefined, ['@claude']), {
  paused: true,
  note: 'gone',
  canRelease: false,
});
assert.deepEqual(handoffReleaseView('antigravity', undefined, members), {
  paused: true,
  note: 'held',
  canRelease: true,
});

// Members not loaded yet: no button until it is known the target is there.
assert.equal(handoffReleaseView('antigravity', undefined, []).canRelease, false);
assert.equal(handoffReleaseView(undefined, undefined, members).note, 'unknown');

console.log('Handoff release view tests passed');
