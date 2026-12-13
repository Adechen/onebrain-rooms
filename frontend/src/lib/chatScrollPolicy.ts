// When the chat view may be moved from code. Moving it while the reader is
// scrolling (wheel or momentum, touch, keys, a held scrollbar) leaves WebKit
// showing a blank area until the next scroll, so following the latest
// message and adding earlier ones wait until the reader is done.

/** Following and other moves wait this long after the reader's last scroll. */
export const USER_SCROLL_SETTLE_MS = 200;
/** Earlier messages are added this long after the scroll comes to rest. */
export const SHOW_EARLIER_IDLE_MS = 150;
export const SHOW_EARLIER_RECENT_MS = 2000;
/** Closer to the top than this (or one screen, if larger) adds earlier messages. */
export const SHOW_EARLIER_THRESHOLD_PX = 200;

export interface ReaderScrollState {
  now: number;
  /** Time of the reader's last scroll input; 0 when none in this chat. */
  lastUserScrollAt: number;
  /** The pointer is held on the view (for example dragging the scrollbar). */
  pointerHeld: boolean;
}

/** Whether the reader is scrolling right now, so code must not move the view. */
export function readerIsScrolling(
  state: ReaderScrollState,
  settleMs = USER_SCROLL_SETTLE_MS,
): boolean {
  return state.pointerHeld || state.now - state.lastUserScrollAt < settleMs;
}

/** How long to wait before the view may be moved from code (0: now). */
export function waitBeforeMovingView(
  state: ReaderScrollState,
  settleMs = USER_SCROLL_SETTLE_MS,
): number {
  if (state.pointerHeld) return settleMs;
  return Math.max(0, settleMs - (state.now - state.lastUserScrollAt));
}

export type ShowEarlierCheck = "show" | "no" | { retryInMs: number };

/**
 * Whether earlier messages should be added without the reader asking: near
 * the top, after the reader scrolled this view, once the scroll has rested.
 * While not yet rested (or the scrollbar is held), check again later.
 */
export function checkShowEarlier(
  state: ReaderScrollState & {
    scrollTop: number;
    viewHeight: number;
    /** A jump to a message scrolls until this time. */
    jumpUntil: number;
  },
): ShowEarlierCheck {
  // No scroll by the reader in this view: a chat opening or laying out.
  if (state.lastUserScrollAt === 0) return "no";
  if (state.now <= state.jumpUntil) return "no";
  if (state.scrollTop >= Math.max(SHOW_EARLIER_THRESHOLD_PX, state.viewHeight)) {
    return "no";
  }
  if (state.pointerHeld) return { retryInMs: SHOW_EARLIER_IDLE_MS };
  const sinceScroll = state.now - state.lastUserScrollAt;
  if (sinceScroll < SHOW_EARLIER_IDLE_MS) {
    return { retryInMs: SHOW_EARLIER_IDLE_MS - sinceScroll };
  }
  return "show";
}

/**
 * The reader's last scroll time once the pointer is let go: a drag that
 * scrolled the view ends now; a plain click scrolled nothing.
 */
export function lastUserScrollAfterRelease(
  state: { now: number; lastUserScrollAt: number; scrolledWhileHeld: boolean },
): number {
  return state.scrolledWhileHeld ? state.now : state.lastUserScrollAt;
}
