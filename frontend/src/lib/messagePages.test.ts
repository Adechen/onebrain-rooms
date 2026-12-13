import assert from 'node:assert/strict';
import type { Message } from '@/types';
import {
  canLoadEarlier,
  mergeLatestPage,
  mergeSincePage,
  prependEarlierPage,
} from './messagePages';

const m = (id: string, text = id): Message =>
  ({ id, text, sender: 'x', isUser: true }) as unknown as Message;
const ids = (messages: Message[]) => messages.map((message) => message.id);

// A refresh overlapping what is loaded keeps the earlier messages read back.
{
  const loaded = { messages: ['1', '2', '3', '4', '5'].map((id) => m(id)), hasMore: true };
  const page = { messages: [m('3'), m('4', 'edited'), m('5'), m('6')], hasMore: true };
  const merged = mergeLatestPage(loaded, page);
  assert.deepEqual(ids(merged.messages), ['1', '2', '3', '4', '5', '6']);
  // Whether more exist is about the oldest loaded one.
  assert.equal(merged.hasMore, true);
  // The page is the truth for what it covers.
  assert.equal(merged.messages[3].text, 'edited');
}
// ...and when it reaches back to the very start of what was loaded.
{
  const loaded = { messages: [m('3'), m('4')], hasMore: true };
  const merged = mergeLatestPage(loaded, { messages: [m('3'), m('4'), m('5')], hasMore: false });
  assert.deepEqual(ids(merged.messages), ['3', '4', '5']);
  assert.equal(merged.hasMore, false);
}
// More than a page arrived meanwhile: start over from the page.
{
  const loaded = { messages: [m('1'), m('2')], hasMore: false };
  const merged = mergeLatestPage(loaded, { messages: [m('8'), m('9')], hasMore: true });
  assert.deepEqual(ids(merged.messages), ['8', '9']);
  assert.equal(merged.hasMore, true);
}
// The history was cleared: nothing left.
assert.deepEqual(
  mergeLatestPage({ messages: [m('1')], hasMore: true }, { messages: [], hasMore: false }),
  { messages: [], hasMore: false },
);

// Reading back adds the page before, without repeats.
{
  const merged = prependEarlierPage(
    { messages: [m('3'), m('4')], hasMore: true },
    { messages: [m('1'), m('2'), m('3')], hasMore: false },
  );
  assert.deepEqual(ids(merged.messages), ['1', '2', '3', '4']);
  assert.equal(merged.hasMore, false);
}

// Jumping to an older message: it and all after it, plus what arrived meanwhile.
{
  const merged = mergeSincePage(
    { messages: [m('5'), m('6'), m('7')], hasMore: true },
    { messages: [m('2'), m('3'), m('4'), m('5'), m('6')], hasMore: true },
  );
  assert.deepEqual(ids(merged.messages), ['2', '3', '4', '5', '6', '7']);
  assert.equal(merged.hasMore, true);
}

// When reading back can show more.
assert.equal(
  canLoadEarlier({ hasMore: true, oldestCreatedAt: undefined, clearedAt: null, inRoundView: false }),
  true,
);
assert.equal(
  canLoadEarlier({ hasMore: false, oldestCreatedAt: undefined, clearedAt: null, inRoundView: false }),
  false,
);
assert.equal(
  canLoadEarlier({ hasMore: true, oldestCreatedAt: undefined, clearedAt: null, inRoundView: true }),
  false,
);
// Cleared after the oldest loaded message: all before it is hidden anyway.
assert.equal(
  canLoadEarlier({
    hasMore: true,
    oldestCreatedAt: '2026-12-13T10:00:00Z',
    clearedAt: '2026-12-13T11:00:00Z',
    inRoundView: false,
  }),
  false,
);
// Cleared before it: messages between the clear point and it are visible.
assert.equal(
  canLoadEarlier({
    hasMore: true,
    oldestCreatedAt: '2026-12-13T12:00:00Z',
    clearedAt: '2026-12-13T11:00:00Z',
    inRoundView: false,
  }),
  true,
);

console.log('messagePages tests passed');
