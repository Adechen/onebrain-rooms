/**
 * The chats to list with a project: its own, and those in no project yet. A
 * group created with no project selected joins one only when the app starts
 * next, so leaving it out would make it vanish once a project is selected.
 */
export const sessionsToList = <T extends { project_id: string | null }>(
  sessions: readonly T[],
  projectId: string,
): T[] =>
  sessions.filter((session) => !session.project_id || session.project_id === projectId);
