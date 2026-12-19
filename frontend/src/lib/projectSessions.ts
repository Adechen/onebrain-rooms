/**
 * The chats to list with a project: its own, and those in no project yet. A
 * new group is created without one and joins a project only when the app
 * starts next, so leaving it out would make it vanish right after creation.
 */
export const sessionsToList = <T extends { project_id: string | null }>(
  sessions: readonly T[],
  projectId: string,
): T[] =>
  sessions.filter((session) => !session.project_id || session.project_id === projectId);
