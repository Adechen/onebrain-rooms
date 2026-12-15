// A long chat is read from the backend in pages: the latest messages when
// it opens or refreshes, older ones as the reader scrolls back, and a
// message with everything after it when the reader jumps to one that is not
// loaded yet. These merge each page into what is already loaded.

import type { Message } from "@/types";

/** Messages read when a chat opens or refreshes, and per page back. */
export const MESSAGE_PAGE_SIZE = 100;
/** Pages read back in one go while they hold only hidden messages. */
export const MAX_EMPTY_PAGES_IN_A_ROW = 5;

export interface LoadedMessages {
  /** Oldest first. */
  messages: Message[];
  /** Older messages exist on the backend before `before`. */
  hasMore: boolean;
  /**
   * Where reading back continues (`before=`): the oldest message read, which
   * may be hidden from the list (so it is not always messages[0]).
   */
  before: string | null;
}

export const NOTHING_LOADED: LoadedMessages = {
  messages: [],
  hasMore: false,
  before: null,
};

/**
 * The latest page after a refresh. Where it overlaps what is loaded, the
 * earlier messages read back before are kept (with where reading back
 * continues). A page that is the whole history (no more before it), or one
 * that does not overlap (more than a page arrived meanwhile), is taken as is.
 */
export function mergeLatestPage(
  loaded: LoadedMessages,
  page: LoadedMessages,
): LoadedMessages {
  if (!page.hasMore) return page;
  if (page.messages.length === 0) {
    // A page of hidden messages only: keep what is loaded, or continue
    // reading back from where this page started.
    return loaded.messages.length > 0 ? loaded : page;
  }
  const overlap = loaded.messages.findIndex(
    (message) => message.id === page.messages[0].id,
  );
  if (overlap > 0) {
    return {
      messages: [...loaded.messages.slice(0, overlap), ...page.messages],
      hasMore: loaded.hasMore,
      before: loaded.before,
    };
  }
  return page;
}

/** A page read back, added before what is loaded. */
export function prependEarlierPage(
  loaded: LoadedMessages,
  page: LoadedMessages,
): LoadedMessages {
  const loadedIds = new Set(loaded.messages.map((message) => message.id));
  return {
    messages: [
      ...page.messages.filter((message) => !loadedIds.has(message.id)),
      ...loaded.messages,
    ],
    hasMore: page.hasMore,
    before: page.before,
  };
}

/**
 * A message and everything after it (read to jump to that message). Loaded
 * messages before the first one it shares with what is loaded stay in front
 * (with where reading back continues); loaded ones it lacks after that
 * (arrived meanwhile, or not sent yet) stay after it. The backend's order is
 * kept as is: equal times must not be re-sorted.
 */
export function mergeSincePage(
  loaded: LoadedMessages,
  page: LoadedMessages,
): LoadedMessages {
  const pageIds = new Set(page.messages.map((message) => message.id));
  const firstShared = loaded.messages.findIndex((message) =>
    pageIds.has(message.id),
  );
  const earlier = firstShared > 0 ? loaded.messages.slice(0, firstShared) : [];
  const later = loaded.messages
    .slice(Math.max(firstShared, 0))
    .filter((message) => !pageIds.has(message.id));
  if (earlier.length > 0) {
    return {
      messages: [...earlier, ...page.messages, ...later],
      hasMore: loaded.hasMore,
      before: loaded.before,
    };
  }
  return {
    messages: [...page.messages, ...later],
    hasMore: page.hasMore,
    before: page.before,
  };
}

/**
 * Whether a page read back moved on. When the backend answers with the same
 * place to continue from (or none) there is nothing more to read.
 */
export function readBackMovedOn(
  previousBefore: string | null,
  page: Pick<LoadedMessages, "before">,
): boolean {
  return page.before !== null && page.before !== previousBefore;
}

/**
 * Whether the answer to a page read back from `requestedBefore` still
 * applies: reading back still continues from there (a jump or a refresh
 * meanwhile may have moved it, even all the way to the start).
 */
export function earlierPageStillApplies(
  requestedBefore: string | null,
  current: Pick<LoadedMessages, "hasMore" | "before">,
): boolean {
  return current.hasMore && current.before === requestedBefore;
}

/**
 * Whether reading back can show anything more: older messages exist, the
 * round view is not on (a round starts at a loaded question), and the
 * oldest loaded message is not already behind the clear point (all before
 * it is hidden).
 */
export function canLoadEarlier({
  hasMore,
  oldestCreatedAt,
  clearedAt,
  inRoundView,
}: {
  hasMore: boolean;
  oldestCreatedAt: string | undefined;
  clearedAt: string | null;
  inRoundView: boolean;
}): boolean {
  if (!hasMore || inRoundView) return false;
  if (!clearedAt) return true;
  const cutoff = Date.parse(clearedAt);
  const oldest = oldestCreatedAt ? Date.parse(oldestCreatedAt) : NaN;
  if (Number.isNaN(cutoff) || Number.isNaN(oldest)) return true;
  return oldest > cutoff;
}

/** Whether the clear point hides this message (the reader cleared up to it). */
export function hiddenByClear(
  message: Pick<Message, "createdAt">,
  clearedAt: string | null,
): boolean {
  if (!clearedAt || !message.createdAt) return false;
  const cutoff = Date.parse(clearedAt);
  const time = Date.parse(message.createdAt);
  return !Number.isNaN(cutoff) && !Number.isNaN(time) && time <= cutoff;
}

/**
 * Per chat, a generation that clearing the history moves on: an answer to a
 * page request made in an earlier generation is stale and must be dropped,
 * or the cleared messages would come back.
 */
export function createPagingGenerations() {
  const generations = new Map<string, number>();
  return {
    current: (sid: string) => generations.get(sid) ?? 0,
    invalidate: (sid: string) => {
      generations.set(sid, (generations.get(sid) ?? 0) + 1);
    },
    /** Whether an answer for `sid` asked in `generation` may still be applied. */
    isCurrent: (sid: string, generation: number, activeSid: string | null) =>
      activeSid === sid && (generations.get(sid) ?? 0) === generation,
  };
}
