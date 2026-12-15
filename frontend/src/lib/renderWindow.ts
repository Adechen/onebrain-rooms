// A long chat renders only its latest messages at first; earlier ones are
// added in steps as the reader scrolls up or jumps to one. Every other
// feature (unread counts, overview, compare, round view) still works on the
// full list; only the rendered rows are windowed.

/** Messages rendered when a chat opens. */
export const RENDER_WINDOW_INITIAL = 40;
/** Messages added each time the reader reaches the top. */
export const RENDER_WINDOW_STEP = 40;
/** Messages shown above one the reader jumps to, for context. */
export const RENDER_WINDOW_TARGET_MARGIN = 5;

/**
 * Index of the first rendered message. The window is pinned by the id of its
 * first message, so new messages extend it instead of sliding it; without a
 * pin (or once that message is gone) it falls back to the latest `initial`.
 */
export function renderWindowStart(
  ids: readonly string[],
  startId: string | null,
  initial = RENDER_WINDOW_INITIAL,
): number {
  if (startId) {
    const index = ids.indexOf(startId);
    if (index >= 0) return index;
  }
  return Math.max(0, ids.length - initial);
}

/**
 * How many of the latest messages to render without a pin. The round view
 * starts at its question, so it renders the whole round.
 */
export function renderWindowInitial(fromFirst: boolean, total: number): number {
  return fromFirst ? total : RENDER_WINDOW_INITIAL;
}

/** The pin that shows `step` more messages above `start`, or null at the top. */
export function earlierStartId(
  ids: readonly string[],
  start: number,
  step = RENDER_WINDOW_STEP,
): string | null {
  if (start <= 0) return null;
  return ids[Math.max(0, start - step)] ?? null;
}

/**
 * The pin that brings `targetId` into the window with a little context above
 * it, or null when it is already rendered or not in the list at all.
 */
export function startIdRevealing(
  ids: readonly string[],
  start: number,
  targetId: string,
  margin = RENDER_WINDOW_TARGET_MARGIN,
): string | null {
  const index = ids.indexOf(targetId);
  if (index < 0 || index >= start) return null;
  return ids[Math.max(0, index - margin)] ?? null;
}
