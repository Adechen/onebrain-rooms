/** A run the user can stop from above the message box. */
export interface StopTarget {
  sessionAgentId: string;
  runId: string;
  name: string;
}

/**
 * The runs going on in a chat, one per member, in the order they appear.
 * A member's latest run counts, under the member's current name.
 */
export const stopTargets = (
  messages: readonly {
    sender: string;
    isUser?: boolean;
    isAgentRunning?: boolean;
    runId?: string;
    sessionAgentId?: string;
  }[],
  members: readonly { id: string; name: string }[],
): StopTarget[] => {
  const targets = new Map<string, StopTarget>();
  for (const message of messages) {
    const { sessionAgentId, runId } = message;
    if (message.isUser || !message.isAgentRunning || !runId || !sessionAgentId) continue;
    const name = members.find((member) => member.id === sessionAgentId)?.name ?? message.sender;
    targets.set(sessionAgentId, { sessionAgentId, runId, name: name.replace(/^@/, '') });
  }
  return [...targets.values()];
};
