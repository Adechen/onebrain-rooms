import assert from 'node:assert/strict';
import { BatchItemNotFoundError, createBatchedRequests, withRetries } from './batchedRequests';

type Item = { id: string; value: number };

async function main() {
  // Requests made together go out as one request; repeats share an item.
  const calls: string[][] = [];
  const get = createBatchedRequests<Item>(
    async (ids) => {
      calls.push(ids);
      return ids.filter((id) => id !== 'missing').map((id) => ({ id, value: id.length }));
    },
    (item) => item.id,
    { maxBatch: 2, delayMs: 0 },
  );
  const results = await Promise.allSettled([
    get('a'),
    get('bb'),
    get('a'),
    get('missing'),
  ]);
  assert.deepEqual(calls, [['a', 'bb'], ['missing']]);
  assert.deepEqual(
    results.map((r) => (r.status === 'fulfilled' ? r.value.value : 'rejected')),
    [1, 2, 1, 'rejected'],
  );

  // A later request is a new batch.
  await get('ccc');
  assert.deepEqual(calls.at(-1), ['ccc']);

  // A failed batch fails each of its requests.
  const failing = createBatchedRequests<Item>(
    async () => {
      throw new Error('offline');
    },
    (item) => item.id,
    { delayMs: 0 },
  );
  const failed = await Promise.allSettled([failing('a'), failing('b')]);
  assert.deepEqual(failed.map((r) => r.status), ['rejected', 'rejected']);

  // A fetcher that throws at once (not a rejected promise) also fails them.
  const throwing = createBatchedRequests<Item>(
    () => {
      throw new Error('bad input');
    },
    (item) => item.id,
    { delayMs: 0 },
  );
  const thrown = await Promise.allSettled([throwing('a')]);
  assert.deepEqual(thrown.map((r) => r.status), ['rejected']);

  assert.ok(
    results[3].status === 'rejected' && results[3].reason instanceof BatchItemNotFoundError,
  );

  // A failure that may pass is tried again after each delay...
  const waits: number[] = [];
  const wait = async (ms: number) => {
    waits.push(ms);
  };
  let attempts = 0;
  const value = await withRetries(
    async () => {
      attempts += 1;
      if (attempts < 3) throw new Error('offline');
      return 'ok';
    },
    [1000, 3000],
    wait,
  );
  assert.equal(value, 'ok');
  assert.deepEqual(waits, [1000, 3000]);
  // ...up to the number of delays.
  attempts = 0;
  await assert.rejects(
    withRetries(async () => {
      attempts += 1;
      throw new Error('offline');
    }, [10], wait),
  );
  assert.equal(attempts, 2);
  // A missing item is not asked for again.
  attempts = 0;
  await assert.rejects(
    withRetries(async () => {
      attempts += 1;
      throw new BatchItemNotFoundError('x');
    }, [10, 10], wait),
    BatchItemNotFoundError,
  );
  assert.equal(attempts, 1);

  console.log('batchedRequests tests passed');
}

void main();
