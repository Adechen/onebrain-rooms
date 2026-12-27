import assert from 'node:assert/strict';
import {
  dismissContextReminders,
  dismissedContextReminders,
  highContextMembers,
  isContextHigh,
  memberContextUsage,
} from './contextUsage';
import type { Member } from '@/types';

const member = (id: string, agentSessionId?: string, status: Member['status'] = 'on') => ({ id, agentSessionId, status });
const reply = (sessionAgentId: string, used: number, sessionId?: string, window = 1_000_000) => ({
  sessionAgentId,
  contextUsage: { used, window, sessionId },
});

// The newest size of the member's current CLI session.
const messages = [reply('a', 150_000, 's1'), reply('b', 9_000, 'x'), reply('a', 210_000, 's1'), { sessionAgentId: 'a' }];
assert.deepEqual(memberContextUsage(member('a', 's1'), messages), { used: 210_000, window: 1_000_000 });
// Right after a reset, and while the first run of the new session goes on.
assert.equal(memberContextUsage(member('a'), messages), null);
assert.equal(memberContextUsage(member('a', 's2'), messages), null);
// Replies stored before the session was recorded, or without a size.
assert.equal(memberContextUsage(member('a', 's1'), [reply('a', 300_000)]), null);
assert.equal(memberContextUsage(member('a', 's1'), [{ sessionAgentId: 'a' }]), null);

// Claude, Antigravity: 200k. Codex: 70% of its smaller window comes first.
assert.equal(isContextHigh({ used: 199_999, window: 1_000_000 }), false);
assert.equal(isContextHigh({ used: 200_000, window: 1_048_576 }), true);
assert.equal(isContextHigh({ used: 180_000, window: 258_400 }), false);
assert.equal(isContextHigh({ used: 181_000, window: 258_400 }), true);

// Several members at once; running, small and unknown ones are left out.
const members = [member('a', 's1'), member('b', 'x'), member('c', 's3'), member('d', 's4', 'run'), member('e')];
const all = [...messages, reply('c', 240_000, 's3'), reply('d', 400_000, 's4'), reply('e', 400_000, 'old')];
const ids = (dismissed: string[]) => highContextMembers(members, all, dismissed).map(({ member: m }) => m.id);
assert.deepEqual(ids([]), ['a', 'c']);

// Dismissed for this CLI session only; works without localStorage.
assert.deepEqual(ids(dismissContextReminders(['s1'])), ['c']);
assert.deepEqual(dismissedContextReminders(), ['s1']);
assert.equal(
  highContextMembers([member('a', 's2')], [reply('a', 250_000, 's2')], dismissedContextReminders()).length,
  1,
);

console.log('contextUsage tests passed');
