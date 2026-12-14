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
 * Each agent's latest message id, so only the latest interruption of an
 * agent offers to continue (an older one was already followed by more work).
 */
export const latestMessageIdBySender = (
  messages: readonly { id: string; sender: string; isAgent?: boolean }[],
): Map<string, string> => {
  const latest = new Map<string, string>();
  for (const message of messages) {
    if (message.isAgent) latest.set(message.sender, message.id);
  }
  return latest;
};
