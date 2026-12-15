import { strict as assert } from 'node:assert';
import { createLatestRequest } from '@/lib/latestRequest';

let open = 'A';
const gate = createLatestRequest(() => open);

// Chat A asks, the user switches to B, B asks; A answers last.
const aCurrent = gate.begin('A');
open = 'B';
const bCurrent = gate.begin('B');
assert.equal(bCurrent(), true, "B's answer applies");
assert.equal(aCurrent(), false, "A's late answer must not overwrite B");

// A refresh of the same chat supersedes the earlier one.
const first = gate.begin('B');
const second = gate.begin('B');
assert.equal(first(), false);
assert.equal(second(), true);

// Switching away without a new request also makes the answer stale.
const pending = gate.begin('B');
open = 'C';
assert.equal(pending(), false);

console.log('latestRequest tests passed');
