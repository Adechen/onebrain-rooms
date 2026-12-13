// A long chat is read from the backend in pages: the latest messages when
// it opens or refreshes, older ones as the reader scrolls back, and a
// message with everything after it when the reader jumps to one that is not
// loaded yet. These merge each page into what is already loaded.

import type { Message } from "@/types";

/** Messages read when a chat opens or refreshes, and per page back. */
export const MESSAGE_PAGE_SIZE = 100;

export interface LoadedMessages {
  /** Oldest first. */
  messages: Message[];
  /** Older messages exist on the backend before the first one. */
  hasMore: boolean;
}

/**
 * The latest page after a refresh. Where it overlaps what is loaded, the
 * earlier messages read before are kept (with whether more exist before
 * them); with no overlap (more than a page arrived meanwhile) the page
 * starts over.
 */
export function mergeLatestPage(
  loaded: LoadedMessages,
  page: LoadedMessages,
): LoadedMessages {
  if (page.messages.length === 0) {
    // Nothing left (the history was cleared), or a page of hidden messages.
    return page.hasMore ? loaded : page;
  }
  const overlap = loaded.messages.findIndex(
    (message) => message.id === page.messages[0].id,
  );
  if (overlap > 0) {
    return {
      messages: [...loaded.messages.slice(0, overlap), ...page.messages],
      hasMore: loaded.hasMore,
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
  };
}

/**
 * A message and everything after it (read to jump to that message). It
 * covers what is loaded; anything loaded that it lacks (arrived meanwhile)
 * stays after it.
 */
export function mergeSincePage(
  loaded: LoadedMessages,
  page: LoadedMessages,
): LoadedMessages {
  const pageIds = new Set(page.messages.map((message) => message.id));
  return {
    messages: [
      ...page.messages,
      ...loaded.messages.filter((message) => !pageIds.has(message.id)),
    ],
    hasMore: page.hasMore,
  };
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
