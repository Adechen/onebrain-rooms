/**
 * Replies that arrived while the reader was scrolled up. The list does not
 * follow new messages then (so the reader keeps their place); this counts
 * the finished replies they have not been to yet, for a "N new ↓" button.
 */
export interface ReplyLike {
  id: string;
  isUser?: boolean;
  isAgentRunning?: boolean;
  isThinking?: boolean;
}

/** Ids of the finished replies (not the reader's own, not still running). */
export const finishedReplyIds = (messages: readonly ReplyLike[]): string[] =>
  messages
    .filter((message) => !message.isUser && !message.isAgentRunning && !message.isThinking)
    .map((message) => message.id);

/** How many of `ids` the reader has not seen. */
export const countUnseen = (ids: readonly string[], seen: ReadonlySet<string>): number =>
  ids.reduce((count, id) => (seen.has(id) ? count : count + 1), 0);

/**
 * How many of `ids` came after the last one the reader has seen. Earlier
 * replies read back from the history (added before what was loaded) are
 * not new, so they are not counted.
 */
export const countUnseenAfterLastSeen = (
  ids: readonly string[],
  seen: ReadonlySet<string>,
): number => {
  let lastSeen = -1;
  for (let index = ids.length - 1; index >= 0; index -= 1) {
    if (seen.has(ids[index])) {
      lastSeen = index;
      break;
    }
  }
  return countUnseen(ids.slice(lastSeen + 1), seen);
};
