// Run with: pnpm exec tsx src/components/MemberTokenList.test.tsx
import assert from 'node:assert/strict';
import React from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import type { MemberTokenEntry } from '../../../shared/types';
import { MemberTokenList } from './MemberTokenList';

const t = (key: string, values?: Record<string, string | number>) =>
  values ? `${key}:${Object.values(values).join()}` : key;
const entry = (agent_name: string | null, total: number, inferred_run_count = 0) =>
  ({ agent_name, run_count: 3, inferred_run_count, total_tokens: total, estimated_cost: 1.5 }) as unknown as MemberTokenEntry;
const render = (members: MemberTokenEntry[], loading = false) =>
  renderToStaticMarkup(<MemberTokenList members={members} loading={loading} t={t} />);

const html = render([entry('claude', 2_000_000), entry(null, 500_000)]);
assert.match(html, /claude.*2M.*width:100%.*buildStats\.memberTokens\.removed.*500,000.*width:25%/s);
assert.match(html, /buildStats\.memberTokens\.runs:3/);
// Only a member with worked-out runs is marked, and the note explains it.
assert.doesNotMatch(html, /≈|memberTokens\.inferred/);
const mixed = render([entry('claude', 2_000_000), entry('codex', 1_000_000, 2)]);
assert.match(mixed, /≈1M.*memberTokens\.inferred/s);
assert.equal(mixed.split('≈').length, 2);
assert.match(render([]), /noTokenData/);
assert.match(render([], true), /animate-pulse/);

console.log('MemberTokenList tests passed');
