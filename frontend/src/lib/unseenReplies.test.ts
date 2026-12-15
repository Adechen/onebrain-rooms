import assert from 'node:assert/strict';
import { countUnseen, countUnseenAfterLastSeen, finishedReplyIds } from './unseenReplies';

const ids = finishedReplyIds([
  { id: 'u', isUser: true },
  { id: 'a' },
  { id: 'run', isAgentRunning: true },
  { id: 'think', isThinking: true },
  { id: 'b' },
]);
assert.deepEqual(ids, ['a', 'b']);
assert.equal(countUnseen(ids, new Set(['a'])), 1);
assert.equal(countUnseen(ids, new Set(['a', 'b'])), 0);
assert.equal(countUnseen([], new Set()), 0);
// Replies read back from the history (added before the seen ones) are not
// new; only those after the last seen reply count.
assert.equal(countUnseenAfterLastSeen(['old1', 'old2', 'a', 'b', 'new'], new Set(['a', 'b'])), 1);
assert.equal(countUnseenAfterLastSeen(['a', 'n1', 'n2'], new Set(['a'])), 2);
assert.equal(countUnseenAfterLastSeen(['x', 'y'], new Set()), 2);
assert.equal(countUnseenAfterLastSeen([], new Set()), 0);
console.log('unseenReplies tests passed');
