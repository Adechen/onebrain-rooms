/** How a held handoff shows up, given whether the user passed it on by hand. */
export type HandoffReleaseState = 'pending' | 'sent' | undefined;

export interface HandoffReleaseView {
  /** The header still says the handoff is paused. */
  paused: boolean;
  note: 'held' | 'pending' | 'sent' | 'gone' | 'unknown';
  /** "Hand to @x anyway" is offered. */
  canRelease: boolean;
}

const handle = (name: string) => name.replace(/^@+/, '').trim().toLowerCase();

/**
 * `memberNames` are the chat's current members; an empty list means they are
 * not loaded yet. A saved release is a delivered one (the server refuses a
 * release whose target is not a live member), so it stays handed over
 * whoever leaves later. Membership only decides whether the button is
 * offered for a handoff not passed on yet.
 */
export function handoffReleaseView(
  target: string | undefined,
  release: HandoffReleaseState,
  memberNames: readonly string[],
): HandoffReleaseView {
  if (!target) return { paused: true, note: 'unknown', canRelease: false };
  if (release === 'sent') return { paused: false, note: 'sent', canRelease: false };
  if (release === 'pending') return { paused: true, note: 'pending', canRelease: false };
  if (memberNames.length === 0) return { paused: true, note: 'held', canRelease: false };
  const present = memberNames.some((name) => handle(name) === handle(target));
  if (!present) return { paused: true, note: 'gone', canRelease: false };
  return { paused: true, note: 'held', canRelease: true };
}
