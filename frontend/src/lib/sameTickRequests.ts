// When a chat opens, refreshMessages and refreshMembers start in the same
// tick and both ask for the agents, the session's agents and the project's
// members. Requests with the same key started in the same tick share one
// fetch. A request started later always fetches again, so a refresh after a
// change never gets an answer from before it.

export type ShareSameTick = <T>(key: string, start: () => Promise<T>) => Promise<T>;

export function createSameTickRequests(): ShareSameTick {
  const pending = new Map<string, Promise<unknown>>();
  return <T,>(key: string, start: () => Promise<T>): Promise<T> => {
    const existing = pending.get(key);
    if (existing) return existing as Promise<T>;
    const request = start();
    pending.set(key, request);
    setTimeout(() => {
      if (pending.get(key) === request) pending.delete(key);
    }, 0);
    return request;
  };
}
