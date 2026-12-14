import type { Message } from '@/types';

/**
 * What to do with a user message whose send failed:
 * - `arrived`: a saved copy with the same client id is already in the chat
 *   (the request went through, only its answer was lost), so it succeeded.
 * - `drop`: the caller tracks the send itself (`onSettled`, as "Continue" and
 *   "Hand to @x anyway" do) and offers its own button again; a second retry
 *   entry on the message would let the same work be sent twice.
 * - `keep`: show the message as unsent with "Send again" and "Discard".
 */
export function failedSendOutcome(
  messages: readonly Pick<Message, 'id' | 'clientMessageId'>[],
  clientMessageId: string,
  options: { onSettled?: unknown },
): 'arrived' | 'drop' | 'keep' {
  const arrived = messages.some(
    (message) =>
      message.id !== clientMessageId && message.clientMessageId === clientMessageId,
  );
  if (arrived) return 'arrived';
  return options.onSettled ? 'drop' : 'keep';
}

/**
 * Client id for a send tied to one message, so pressing its button again
 * after a lost answer returns the saved message instead of a second one.
 */
export const stableClientMessageId = (kind: 'handoff' | 'resume', messageId: string) =>
  `msg-user-${kind}-${messageId}`;
