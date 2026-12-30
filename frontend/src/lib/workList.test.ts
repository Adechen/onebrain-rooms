// Run with: pnpm exec tsx src/lib/workList.test.ts
import assert from 'node:assert/strict';
import { plainItemText, workListProgress } from './workList';

const items = ['done', 'done', 'doing', 'blocked', 'todo'].map((status) => ({ status: status as never }));
assert.deepEqual(workListProgress(items), { total: 5, done: 2, blocked: 1, remaining: 2 });
assert.deepEqual(workListProgress([]), { total: 0, done: 0, blocked: 0, remaining: 0 });

assert.equal(plainItemText('1. 支援 `step`，**畫出波形**'), '1. 支援 step，畫出波形');
assert.equal(plainItemText('2 ** 3 and a_b'), '2 ** 3 and a_b');

console.log('workList tests passed');
