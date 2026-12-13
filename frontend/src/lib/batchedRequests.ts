// Requests for single items made close together (for example every reply in
// a chat asking for its changed files as it mounts) are gathered and sent as
// one request per batch of up to `maxBatch` items.

/** The batch answered, without this item: asking again will not help. */
export class BatchItemNotFoundError extends Error {
  constructor(id: string) {
    super("Not found: " + id);
    this.name = "BatchItemNotFoundError";
  }
}

/**
 * Runs `request`, and after a failure that may pass (not a missing item)
 * tries again after each delay in turn.
 */
export async function withRetries<T>(
  request: () => Promise<T>,
  delaysMs: number[],
  wait: (ms: number) => Promise<void> = (ms) =>
    new Promise((resolve) => setTimeout(resolve, ms)),
): Promise<T> {
  for (let attempt = 0; ; attempt += 1) {
    try {
      return await request();
    } catch (error) {
      if (error instanceof BatchItemNotFoundError || attempt >= delaysMs.length) {
        throw error;
      }
      await wait(delaysMs[attempt]);
    }
  }
}

export interface BatchedRequestsOptions {
  /** Most items per request. */
  maxBatch?: number;
  /** How long to gather requests before sending them (ms). */
  delayMs?: number;
}

export function createBatchedRequests<T>(
  fetchBatch: (ids: string[]) => Promise<T[]>,
  idOf: (item: T) => string,
  { maxBatch = 100, delayMs = 10 }: BatchedRequestsOptions = {},
): (id: string) => Promise<T> {
  type Waiter = { resolve: (item: T) => void; reject: (error: unknown) => void };
  let queue = new Map<string, Waiter[]>();
  let timer: ReturnType<typeof setTimeout> | null = null;

  const send = (ids: string[], waiters: Map<string, Waiter[]>) => {
    // Started inside a promise so a fetcher that throws at once still
    // rejects its waiters instead of leaving them pending.
    Promise.resolve().then(() => fetchBatch(ids)).then(
      (items) => {
        const byId = new Map(items.map((item) => [idOf(item), item]));
        for (const id of ids) {
          const item = byId.get(id);
          for (const waiter of waiters.get(id) ?? []) {
            if (item) waiter.resolve(item);
            else waiter.reject(new BatchItemNotFoundError(id));
          }
        }
      },
      (error) => {
        for (const id of ids) {
          for (const waiter of waiters.get(id) ?? []) waiter.reject(error);
        }
      },
    );
  };

  const flush = () => {
    timer = null;
    const waiters = queue;
    queue = new Map();
    const ids = [...waiters.keys()];
    for (let start = 0; start < ids.length; start += maxBatch) {
      send(ids.slice(start, start + maxBatch), waiters);
    }
  };

  return (id: string) =>
    new Promise<T>((resolve, reject) => {
      const waiters = queue.get(id);
      if (waiters) waiters.push({ resolve, reject });
      else queue.set(id, [{ resolve, reject }]);
      timer ??= setTimeout(flush, delayMs);
    });
}
