// When the chat view may be moved from code. Moving it while the reader is
// scrolling (wheel or momentum, touch, keys, a held scrollbar) leaves WebKit
// showing a blank area until the next scroll, so following the latest
// message and adding earlier ones wait until the reader is done.

/** Following and other moves wait this long after the reader's last scroll. */
export const USER_SCROLL_SETTLE_MS = 200;
/** Earlier messages are added this long after the scroll comes to rest. */
export const SHOW_EARLIER_IDLE_MS = 150;
/** ...and only this soon after the reader scrolled, never while a chat lays out. */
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

/** Whether earlier messages should be added without the reader asking. */
export function shouldShowEarlierAutomatically(
  state: ReaderScrollState & {
    scrollTop: number;
    viewHeight: number;
    /** A jump to a message scrolls until this time. */
    jumpUntil: number;
  },
): boolean {
  if (state.pointerHeld || state.now <= state.jumpUntil) return false;
  const sinceScroll = state.now - state.lastUserScrollAt;
  if (sinceScroll < SHOW_EARLIER_IDLE_MS || sinceScroll >= SHOW_EARLIER_RECENT_MS) {
    return false;
  }
  return state.scrollTop < Math.max(SHOW_EARLIER_THRESHOLD_PX, state.viewHeight);
}
