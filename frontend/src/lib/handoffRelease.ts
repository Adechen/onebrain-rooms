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
 * not loaded yet. A release only counts while its target is still a member:
 * a message to someone who left reaches nobody, even if it was saved.
 */
export function handoffReleaseView(
  target: string | undefined,
  release: HandoffReleaseState,
  memberNames: readonly string[],
): HandoffReleaseView {
  if (!target) return { paused: true, note: 'unknown', canRelease: false };
  if (release === 'pending') return { paused: true, note: 'pending', canRelease: false };
  if (memberNames.length === 0) return { paused: true, note: 'held', canRelease: false };
  const present = memberNames.some((name) => handle(name) === handle(target));
  if (!present) return { paused: true, note: 'gone', canRelease: false };
  if (release === 'sent') return { paused: false, note: 'sent', canRelease: false };
  return { paused: true, note: 'held', canRelease: true };
}
