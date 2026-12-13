import assert from 'node:assert/strict';
import type { Message } from '@/types';
import {
  canLoadEarlier,
  createPagingGenerations,
  earlierPageStillApplies,
  hiddenByClear,
  mergeLatestPage,
  mergeSincePage,
  NOTHING_LOADED,
  prependEarlierPage,
  readBackMovedOn,
  type LoadedMessages,
} from './messagePages';

const m = (id: string, text = id): Message =>
  ({ id, text, sender: 'x', isUser: true }) as unknown as Message;
const ids = (messages: Message[]) => messages.map((message) => message.id);
const loadedOf = (list: string[], hasMore: boolean, before = list[0] ?? null): LoadedMessages => ({
  messages: list.map((id) => m(id)),
  hasMore,
  before,
});

// A refresh overlapping what is loaded keeps the earlier messages read back.
{
  const loaded = loadedOf(['1', '2', '3', '4', '5'], true, '0');
  const page = { messages: [m('3'), m('4', 'edited'), m('5'), m('6')], hasMore: true, before: '3' };
  const merged = mergeLatestPage(loaded, page);
  assert.deepEqual(ids(merged.messages), ['1', '2', '3', '4', '5', '6']);
  // Where reading back continues is about the oldest loaded one.
  assert.equal(merged.hasMore, true);
  assert.equal(merged.before, '0');
  // The page is the truth for what it covers.
  assert.equal(merged.messages[3].text, 'edited');
}
// A page that is the whole history wins, even where it overlaps.
{
  const merged = mergeLatestPage(loadedOf(['1', '2', '3'], true), loadedOf(['2', '3'], false));
  assert.deepEqual(ids(merged.messages), ['2', '3']);
  assert.equal(merged.hasMore, false);
}
// More than a page arrived meanwhile: start over from the page.
{
  const merged = mergeLatestPage(loadedOf(['1', '2'], false), loadedOf(['8', '9'], true));
  assert.deepEqual(ids(merged.messages), ['8', '9']);
  assert.equal(merged.hasMore, true);
}
// The history was cleared: nothing left.
assert.deepEqual(mergeLatestPage(loadedOf(['1'], true), NOTHING_LOADED), NOTHING_LOADED);
// The latest page held only hidden messages: opening a chat can still read
// back from where it started.
{
  const page = { messages: [], hasMore: true, before: 'h1' };
  assert.deepEqual(mergeLatestPage(NOTHING_LOADED, page), page);
  // ...and a refresh like that keeps what is loaded.
  const loaded = loadedOf(['1'], true, '0');
  assert.deepEqual(mergeLatestPage(loaded, page), loaded);
}

// Reading back adds the page before, without repeats.
{
  const merged = prependEarlierPage(loadedOf(['3', '4'], true), loadedOf(['1', '2', '3'], false));
  assert.deepEqual(ids(merged.messages), ['1', '2', '3', '4']);
  assert.equal(merged.hasMore, false);
  assert.equal(merged.before, '1');
}
// A page of hidden messages only moves the place to continue from.
{
  const merged = prependEarlierPage(loadedOf(['5'], true, '5'), { messages: [], hasMore: true, before: 'h2' });
  assert.deepEqual(ids(merged.messages), ['5']);
  assert.equal(merged.before, 'h2');
  assert.equal(readBackMovedOn('5', merged), true);
}
// The backend answering with the same place (or none) did not move on.
assert.equal(readBackMovedOn('5', { before: '5' }), false);
assert.equal(readBackMovedOn('5', { before: null }), false);

// Jumping to an older message: it and all after it, plus what arrived meanwhile.
{
  const merged = mergeSincePage(
    loadedOf(['5', '6', '7'], true),
    { messages: ['2', '3', '4', '5', '6'].map((id) => m(id)), hasMore: true, before: '2' },
  );
  assert.deepEqual(ids(merged.messages), ['2', '3', '4', '5', '6', '7']);
  assert.equal(merged.hasMore, true);
  assert.equal(merged.before, '2');
}
// A jump to a message already behind loaded ones (two jumps, or reading back
// at the same time): the loaded earlier ones stay in front, in order.
{
  const merged = mergeSincePage(loadedOf(['1', '2', '3', '4'], false), loadedOf(['2', '3', '4'], true));
  assert.deepEqual(ids(merged.messages), ['1', '2', '3', '4']);
  assert.equal(merged.hasMore, false);
  assert.equal(merged.before, '1');
}
// Equal times keep the backend's order (nothing is re-sorted by time).
{
  const merged = mergeSincePage(loadedOf(['b', 'a'], true), loadedOf(['c', 'b', 'a'], true));
  assert.deepEqual(ids(merged.messages), ['c', 'b', 'a']);
}
// Nothing shared (only unsent messages loaded): they stay after the page.
{
  const merged = mergeSincePage(loadedOf(['local'], false), loadedOf(['1', '2'], true));
  assert.deepEqual(ids(merged.messages), ['1', '2', 'local']);
}

// When reading back can show more.
const can = (over: Partial<Parameters<typeof canLoadEarlier>[0]>) =>
  canLoadEarlier({ hasMore: true, oldestCreatedAt: undefined, clearedAt: null, inRoundView: false, ...over });
assert.equal(can({}), true);
assert.equal(can({ hasMore: false }), false);
assert.equal(can({ inRoundView: true }), false);
// Cleared after the oldest loaded message: all before it is hidden anyway.
assert.equal(can({ oldestCreatedAt: '2026-12-13T10:00:00Z', clearedAt: '2026-12-13T11:00:00Z' }), false);
// Cleared before it: messages between the clear point and it are visible.
assert.equal(can({ oldestCreatedAt: '2026-12-13T12:00:00Z', clearedAt: '2026-12-13T11:00:00Z' }), true);

// A message the clear point hides.
assert.equal(hiddenByClear({ createdAt: '2026-12-13T10:00:00Z' }, '2026-12-13T11:00:00Z'), true);
assert.equal(hiddenByClear({ createdAt: '2026-12-13T12:00:00Z' }, '2026-12-13T11:00:00Z'), false);
assert.equal(hiddenByClear({ createdAt: '2026-12-13T10:00:00Z' }, null), false);

// An answer that arrives after the history was cleared is dropped...
{
  const generations = createPagingGenerations();
  const asked = generations.current('a');
  generations.invalidate('a');
  assert.equal(generations.isCurrent('a', asked, 'a'), false);
  // ...as is one for a chat the reader is not in.
  assert.equal(generations.isCurrent('a', generations.current('a'), 'b'), false);
  // Leaving a chat moves its generation on (A, then B, then back to A): an
  // answer asked on the earlier visit to A is stale on the next one.
  const firstVisit = generations.current('a');
  generations.invalidate('a'); // left A
  assert.equal(generations.isCurrent('a', firstVisit, 'a'), false);
  assert.equal(generations.isCurrent('a', generations.current('a'), 'a'), true);
  // Other chats are not affected.
  assert.equal(generations.isCurrent('b', generations.current('b'), 'b'), true);
}

// A page read back from 201 while a jump read everything (back to 1): the
// late answer no longer applies and must not move reading back to 101.
{
  let paging = { hasMore: true, before: '201' as string | null };
  const requestedBefore = paging.before;
  const afterJump = mergeSincePage(
    { messages: ['201', '202'].map((id) => m(id)), ...paging },
    { messages: ['1', '2', '201', '202'].map((id) => m(id)), hasMore: false, before: '1' },
  );
  paging = { hasMore: afterJump.hasMore, before: afterJump.before };
  assert.deepEqual(paging, { hasMore: false, before: '1' });
  assert.equal(earlierPageStillApplies(requestedBefore, paging), false);
  // Still reading back from the same place: it applies.
  assert.equal(earlierPageStillApplies('201', { hasMore: true, before: '201' }), true);
}

console.log('messagePages tests passed');
