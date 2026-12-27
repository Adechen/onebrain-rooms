import type { Member, Message } from '@/types';

export interface ContextUsage {
  used: number;
  window: number;
}

/** Above this many tokens, or this share of a smaller window, a reset is suggested. */
const HIGH_TOKENS = 200_000;
const HIGH_SHARE = 0.7;

type UsageMember = Pick<Member, 'id' | 'agentSessionId'>;
type UsageMessage = Pick<Message, 'sessionAgentId' | 'contextUsage'>;

/**
 * How full the member's current CLI session was after its last run. Null when
 * unknown: the member was reset, has not run since, or its runtime does not
 * say. Sizes of an earlier CLI session never count.
 */
export const memberContextUsage = (
  member: UsageMember,
  messages: readonly UsageMessage[],
): ContextUsage | null => {
  if (!member.agentSessionId) return null;
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    const { sessionAgentId, contextUsage } = messages[index];
    if (sessionAgentId === member.id && contextUsage?.sessionId === member.agentSessionId) {
      return { used: contextUsage.used, window: contextUsage.window };
    }
  }
  return null;
};

export const isContextHigh = ({ used, window }: ContextUsage): boolean =>
  used >= Math.min(HIGH_TOKENS, window * HIGH_SHARE);

export interface HighContextMember<M> {
  member: M;
  usage: ContextUsage;
}

/** Members not running, whose context is high and whose reminder was not dismissed. */
export const highContextMembers = <M extends UsageMember & Pick<Member, 'status'>>(
  members: readonly M[],
  messages: readonly UsageMessage[],
  dismissed: readonly string[],
): HighContextMember<M>[] =>
  members.flatMap((member) => {
    // A running member cannot be reset, so there is nothing to offer yet.
    if (member.status === 'run' || dismissed.includes(member.agentSessionId ?? '')) return [];
    const usage = memberContextUsage(member, messages);
    return usage && isContextHigh(usage) ? [{ member, usage }] : [];
  });

const STORAGE_KEY = 'onebrain-context-reminder-dismissed';
const MAX_DISMISSED = 200;

const readStored = (): string[] => {
  try {
    const parsed: unknown = JSON.parse(window.localStorage.getItem(STORAGE_KEY) ?? '[]');
    return Array.isArray(parsed) ? parsed.filter((id): id is string => typeof id === 'string') : [];
  } catch {
    return [];
  }
};

// Kept here too, so a dismissal holds when storage is disabled.
let dismissedIds: string[] | null = null;

/** CLI sessions whose reminder the user has dismissed. */
export const dismissedContextReminders = (): string[] => (dismissedIds ??= readStored());

export const dismissContextReminders = (agentSessionIds: readonly string[]): string[] => {
  dismissedIds = [...new Set([...dismissedContextReminders(), ...agentSessionIds])].slice(-MAX_DISMISSED);
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(dismissedIds));
  } catch {
    // Storage may be disabled.
  }
  return dismissedIds;
};
