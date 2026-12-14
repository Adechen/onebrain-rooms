// Run with: pnpm exec tsx src/lib/projectBuilds.test.ts
import assert from 'node:assert/strict';
import {
  buildDuration,
  formatBytes,
  hasRunningBuild,
  parseArtifactPaths,
  shortCommit,
} from './projectBuilds';

assert.deepEqual(parseArtifactPaths(' out/app \n\n  dist\n'), ['out/app', 'dist']);
assert.deepEqual(parseArtifactPaths(''), []);

assert.equal(shortCommit('0123456789abcdef'), '0123456');
assert.equal(shortCommit(null), '-');

assert.equal(formatBytes(2048), '2.0 KB');
assert.equal(formatBytes(5 * 1024 * 1024), '5.0 MB');

const started = '2026-12-14T10:00:00.000Z';
assert.equal(
  buildDuration({ started_at: started, finished_at: '2026-12-14T10:03:12.000Z' }),
  '3m12s',
);
assert.equal(
  buildDuration({ started_at: started, finished_at: null }, Date.parse('2026-12-14T10:00:42.000Z')),
  '42s',
);
assert.equal(buildDuration({ started_at: 'nope', finished_at: null }), '-');

assert.equal(hasRunningBuild([{ status: 'succeeded' as never }, { status: 'running' as never }]), true);
assert.equal(hasRunningBuild([{ status: 'failed' as never }]), false);

console.log('projectBuilds tests passed');

{
  const { BuildRequestGate } = await import('./projectBuilds');

  // A list asked before a start must not replace the started build.
  const gate = new BuildRequestGate();
  const initialList = gate.list();
  const start = gate.action();
  assert.equal(start(), true);
  gate.started();
  assert.equal(initialList(), false, 'a list from before the start is dropped');
  const poll = gate.list();
  assert.equal(poll(), true, 'a list asked after the start is kept');

  // Polling answers that overtake each other keep the newest.
  const older = gate.list();
  const newer = gate.list();
  assert.equal(older(), false);
  assert.equal(newer(), true);

  // A→B→A: everything from before a switch is dropped, actions included.
  const save = gate.action();
  const list = gate.list();
  gate.reset();
  gate.reset();
  assert.equal(save(), false);
  assert.equal(list(), false);
  assert.equal(gate.action()(), true);
}

console.log('BuildRequestGate tests passed');
