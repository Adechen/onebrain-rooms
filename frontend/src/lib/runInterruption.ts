import type { JsonValue } from '@/types';

/** Why an agent's run ended without finishing its reply. */
export type InterruptionReason =
  | 'timeout'
  | 'quota'
  | 'rate_limit'
  | 'overloaded'
  | 'auth'
  | 'context_limit'
  | 'setup'
  | 'stopped'
  | 'failed';

const ERROR_TYPE_REASONS: Record<string, InterruptionReason> = {
  quota_exceeded: 'quota',
  rate_limit_exceeded: 'rate_limit',
  server_overloaded: 'overloaded',
  authentication_failed: 'auth',
  context_limit_exceeded: 'context_limit',
  setup_required: 'setup',
};

const asObject = (value: JsonValue | undefined): Record<string, JsonValue> | undefined =>
  value && typeof value === 'object' && !Array.isArray(value)
    ? (value as Record<string, JsonValue>)
    : undefined;

/**
 * The interruption an agent message reports: the runner stores a failed run
 * as `meta.error` (with the executor's `error_type`), and a stopped run as
 * the `agent.stopped` notice. Anything else is a finished reply.
 */
export const interruptionFromMeta = (
  meta: JsonValue | undefined,
): InterruptionReason | undefined => {
  const obj = asObject(meta);
  if (!obj) return undefined;
  if (asObject(obj.i18n)?.key === 'agent.stopped') return 'stopped';
  const error = asObject(obj.error);
  if (!error) return undefined;
  const type = asObject(error.error_type)?.type;
  if (typeof type === 'string' && ERROR_TYPE_REASONS[type]) return ERROR_TYPE_REASONS[type];
  const content = typeof error.content === 'string' ? error.content : '';
  return /timed out|timeout/i.test(content) ? 'timeout' : 'failed';
};

/**
 * Each chat member's latest message id, keyed by session agent, so only the
 * latest interruption of a member offers to continue (an older one was
 * already followed by more work).
 */
export const latestMessageIdBySessionAgent = (
  messages: readonly { id: string; isAgent?: boolean; sessionAgentId?: string }[],
): Map<string, string> => {
  const latest = new Map<string, string>();
  for (const message of messages) {
    if (message.isAgent && message.sessionAgentId) latest.set(message.sessionAgentId, message.id);
  }
  return latest;
};

/** Queue states in which the member is still busy with or about to take work. */
const BUSY_QUEUE_STATUSES = new Set([
  'queued',
  'starting',
  'processing',
  'running',
  'waiting_approval',
  'stopping',
]);

/**
 * The member handle "Continue" should address for this message, or null when
 * it must not be offered: not the member's latest message, the member left
 * the chat, is running or has queued work, or a continue is already on its
 * way. The handle is the member's current name, not the one on the message.
 */
export const resumeTargetFor = (
  message: { id: string; interruption?: InterruptionReason; sessionAgentId?: string },
  context: {
    latestIds: Map<string, string>;
    members: readonly { id: string; name: string; status: string }[];
    queueStatuses: Record<string, string | undefined>;
    pending: ReadonlySet<string>;
  },
): string | null => {
  const sessionAgentId = message.sessionAgentId;
  if (!message.interruption || !sessionAgentId) return null;
  if (context.latestIds.get(sessionAgentId) !== message.id) return null;
  if (context.pending.has(sessionAgentId)) return null;
  const member = context.members.find((candidate) => candidate.id === sessionAgentId);
  // Only a member known to be idle: running, stopping, waiting for approval
  // and dead members all refuse a new turn or are busy with one.
  if (!member || member.status !== 'on') return null;
  const queueStatus = context.queueStatuses[sessionAgentId];
  if (queueStatus && BUSY_QUEUE_STATUSES.has(queueStatus)) return null;
  return member.name;
};
