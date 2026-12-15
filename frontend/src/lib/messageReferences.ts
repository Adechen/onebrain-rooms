import type { Message, QuotedMessageReference } from '@/types';

const summarizeMessageContent = (content: string): string => {
  const normalized = content.trim().replace(/\s+/g, ' ');
  if (!normalized) return '';
  return normalized.length > 140
    ? `${normalized.slice(0, 137)}...`
    : normalized;
};

const toMessageReference = (message: Message): QuotedMessageReference => {
  const content = message.replyText ?? message.text;
  return {
    id: message.id,
    sender: message.isUser ? 'You' : message.sender,
    content,
    summary: summarizeMessageContent(content),
  };
};

/**
 * Hydrates message-to-message relationships after backend messages are mapped.
 * Explicit user quotes and implicit agent-to-agent source messages are kept
 * separate so the UI can render them with different visual weight.
 */
// Messages a loaded message quotes or answers but that are not loaded
// themselves (a long chat loads its latest messages first). Read once by id
// and kept, so the quote still shows.
const referencedMessages = new Map<string, Message>();

/** Keep messages read for the quotes that point at them. */
export const rememberReferencedMessages = (messages: Message[]): void => {
  for (const message of messages) referencedMessages.set(message.id, message);
};

/** Ids quoted or answered by these messages that are neither loaded nor kept. */
export const missingReferenceIds = (messages: Message[]): string[] => {
  const loaded = new Set(messages.map((message) => message.id));
  const missing = new Set<string>();
  for (const message of messages) {
    for (const id of [
      message.quotedMessage ? undefined : message.referenceMessageId,
      message.isAgent && !message.agentSourceMessage
        ? message.sourceMessageId
        : undefined,
    ]) {
      if (id && !loaded.has(id) && !referencedMessages.has(id)) missing.add(id);
    }
  }
  return [...missing];
};

export const resolveMessageReferences = (messages: Message[]): Message[] => {
  const loadedById = new Map(messages.map((message) => [message.id, message]));
  const messagesById = {
    get: (id: string) => loadedById.get(id) ?? referencedMessages.get(id),
  };

  return messages.map((message) => {
    let resolved = message;

    if (!resolved.quotedMessage && resolved.referenceMessageId) {
      const referenced = messagesById.get(resolved.referenceMessageId);
      if (referenced) {
        resolved = {
          ...resolved,
          quotedMessage: toMessageReference(referenced),
        };
      }
    }

    if (
      !resolved.agentSourceMessage &&
      resolved.isAgent &&
      resolved.sourceMessageId
    ) {
      const source = messagesById.get(resolved.sourceMessageId);
      if (source?.isAgent && source.id !== resolved.id) {
        resolved = {
          ...resolved,
          agentSourceMessage: toMessageReference(source),
        };
      }
    }

    return resolved;
  });
};
