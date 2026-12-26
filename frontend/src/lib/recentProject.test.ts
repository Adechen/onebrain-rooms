import assert from 'node:assert/strict';
import { mostRecentlyActiveProjectId } from './recentProject';

// The project with the most recent chat wins, not the newest project.
assert.equal(
  mostRecentlyActiveProjectId(['new', 'main'], {
    new: [{ updated_at: '2026-12-24T10:00:00Z' }],
    main: [{ updated_at: '2026-12-20T10:00:00Z' }, { updated_at: '2026-12-26T09:00:00Z' }],
  }),
  'main',
);
// Projects without chats, or whose chats failed to load, fall back to the first.
assert.equal(mostRecentlyActiveProjectId(['a', 'b'], {}), 'a');
assert.equal(mostRecentlyActiveProjectId(['a', 'b'], { b: [{ updated_at: 'bad' }] }), 'a');
assert.equal(mostRecentlyActiveProjectId([], {}), null);

console.log('recentProject tests passed.');
