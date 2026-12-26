type SessionActivity = { updated_at: string };

/**
 * The project whose newest chat was touched last, or the first project when
 * none has a chat. Used when the app does not remember which project was open.
 */
export const mostRecentlyActiveProjectId = (
  projectIds: string[],
  sessionsByProject: Record<string, SessionActivity[] | undefined>,
): string | null => {
  let best: { id: string; at: number } | null = null;
  for (const id of projectIds) {
    for (const session of sessionsByProject[id] ?? []) {
      const at = Date.parse(session.updated_at);
      if (Number.isFinite(at) && (!best || at > best.at)) best = { id, at };
    }
  }
  return best?.id ?? projectIds[0] ?? null;
};
