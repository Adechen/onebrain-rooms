import assert from 'node:assert/strict';
import { createSameTickRequests } from './sameTickRequests';

const share = createSameTickRequests();
let calls = 0;
const fetchValue = () => {
  calls += 1;
  return Promise.resolve(calls);
};

// Same key, same tick: one fetch, both callers get its answer.
const [first, second] = await Promise.all([
  share('agents', fetchValue),
  share('agents', fetchValue),
]);
assert.equal(calls, 1);
assert.equal(first, 1);
assert.equal(second, 1);

// Another key fetches on its own.
await share('members', fetchValue);
assert.equal(calls, 2);

// A later tick fetches again, even with the same key.
await new Promise((resolve) => setTimeout(resolve, 0));
assert.equal(await share('agents', fetchValue), 3);

// A failure reaches every caller of that tick.
const failing = () => Promise.reject(new Error('down'));
const results = await Promise.allSettled([
  share('broken', failing),
  share('broken', failing),
]);
assert.deepEqual(
  results.map((result) => result.status),
  ['rejected', 'rejected'],
);

console.log('sameTickRequests tests passed');
