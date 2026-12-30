// Run with: pnpm exec tsx src/components/WorkBoardPage.test.tsx
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { JSDOM } from 'jsdom';
import React, { act } from 'react';
import type { BoardGroup, WorkBoard } from '../../../shared/types';

const dom = new JSDOM('<!doctype html><div id="root"></div>', {
  url: 'http://localhost',
  // The page counts as shown, so coming back to it refreshes.
  pretendToBeVisual: true,
});
Object.assign(globalThis, {
  window: dom.window,
  document: dom.window.document,
  HTMLElement: dom.window.HTMLElement,
  localStorage: dom.window.localStorage,
  IS_REACT_ACT_ENVIRONMENT: true,
});

// Loaded after the DOM exists: React checks for one when it is imported.
const { createRoot } = await import('react-dom/client');

const ago = (minutes: number) => new Date(Date.now() - minutes * 60_000).toISOString();
const none = { total: 0, commits: [] };
const group = (id: string, extra: Record<string, unknown> = {}) =>
  ({
    session_id: id,
    project_id: null,
    title: id,
    working: [],
    workflow: 'idle',
    todos: [],
    in_review: none,
    passed: none,
    ready_to_push: false,
    commits_unknown: false,
    results: [],
    schedules: [],
    ...extra,
  }) as unknown as BoardGroup;
const commit = (sha: string, status: string, reviewers: string[]) => ({
  sha: sha.repeat(40),
  subject: `commit ${sha}`,
  status,
  reviewers,
});

const board = {
  groups: [
    group('OneBrain', {
      project_id: 'p1',
      working: [{ name: '@claude', state: 'running', since: ago(12) }],
      in_review: {
        total: 7,
        commits: [commit('a', 'changes_requested', ['codex']), commit('b', 'pending', ['codex', 'antigravity'])],
      },
      results: [{ id: 'r1', member: 'claude', text: '看板**完成**', created_at: ago(180) }],
    }),
    group('報告', {
      working: [{ name: 'codex', state: 'waitingapproval', since: ago(1) }],
      todos: [
        { id: 't1', kind: 'executor_approval', title: 'Tool approval needed: Bash', body: 'rm x', created_at: ago(3) },
        { id: 't2', kind: 'something_new', title: 'A later kind', body: null, created_at: ago(3) },
      ],
      passed: { total: 1, commits: [commit('c', 'passed', ['codex'])] },
      ready_to_push: true,
      schedules: [{ id: 's1', title: '每日彙整', next_run_at: ago(-60) }],
    }),
    group('壞掉的硬碟', {
      commits_unknown: true,
      workflow: 'waiting',
      todos: [
        { id: 'w1', kind: 'workflow_input', title: 'Ship', body: 'Ship: 哪個版本？', created_at: ago(3) },
        { id: 'w2', kind: 'workflow_approval', title: 'Ship', body: 'Ship: 部署', created_at: ago(3) },
      ],
    }),
    group('安靜的群組'),
  ],
  work_lists: [
    {
      file: '/w/TODO.md',
      session_ids: ['OneBrain', '報告'],
      done: 3,
      total: 8,
      doing: ['支援 `bode`'],
      blocked: ['圖要放哪裡？'],
      problem: null,
      next_run_at: ago(-120),
    },
  ],
} as unknown as WorkBoard;

let answer: () => Response = () =>
  new Response(JSON.stringify({ success: true, data: board }), {
    headers: { 'Content-Type': 'application/json' },
  });
const good = answer;
const asked: string[] = [];
globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
  asked.push(`${init?.method ?? 'GET'} ${String(input)}`);
  return answer();
}) as typeof fetch;

const { WorkspaceContext } = await import('@/context/WorkspaceContext');
const { WorkBoardPage } = await import('./WorkBoardPage');
const { boardCards } = await import('@/lib/workBoard');

const translator = (locale: string) => {
  const texts = Object.assign(
    {},
    ...['common', 'workspace'].map((name) =>
      JSON.parse(readFileSync(`src/locales/${locale}/${name}.json`, 'utf8')),
    ),
  ) as Record<string, string>;
  return (key: string, params: Record<string, string | number> = {}) => {
    assert.ok(texts[key], `${locale}: missing text ${key}`);
    return texts[key].replace(/\{(\w+)\}/g, (_, name: string) => {
      assert.ok(name in params, `${locale}: ${key} lacks {${name}}`);
      return String(params[name]);
    });
  };
};

// Every text the cards can show exists in every language.
for (const locale of ['en', 'es', 'fr', 'ja', 'ko', 'zh', 'zh-TW']) {
  const t = translator(locale);
  const all = ['running', 'paused', 'failed'].map((workflow) =>
    group(workflow, {
      workflow,
      working: [
        { name: 'a', state: 'stopping', since: null },
        { name: 'b', state: 'waitingapproval', since: null },
      ],
      todos: [
        'workflow_input',
        'workflow_confirmation',
        'workflow_approval',
        'workflow_permission',
        'workflow_review',
        'chat_agent_failed',
        'chat_mention_failed',
        'workflow_execution_failed',
        'worktree_conflict',
        'worktree_cleanup_failed',
      ].map((kind) => ({ id: kind, kind, title: 'x', body: null, created_at: ago(3000) })),
    }),
  );
  boardCards({ groups: [...all, ...board.groups], work_lists: board.work_lists }, Date.now(), t);
}

const opened: unknown[] = [];
const value = {
  locale: 'zh-TW',
  t: translator('zh-TW'),
} as unknown as React.ComponentProps<typeof WorkspaceContext.Provider>['value'];
const settle = () =>
  act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 10));
  });
const container = document.getElementById('root')!;
const root = createRoot(container);
await act(async () =>
  root.render(
    <WorkspaceContext.Provider value={value}>
      <WorkBoardPage onOpen={(...args) => opened.push(args)} />
    </WorkspaceContext.Provider>,
  ),
);
await settle();
assert.deepEqual(asked, ['GET /api/chat/board']);

const column = (name: string) => container.querySelector(`[data-column="${name}"]`)!;
const count = (name: string) => column(name).querySelector('.ui-count')!.textContent;

const needsYou = column('needsYou').textContent!;
assert.match(needsYou, /圖要放哪裡？/);
assert.match(needsYou, /工具等你核准/);
assert.match(needsYou, /A later kind/, 'an unknown kind keeps its own title');
assert.match(needsYou, /工作流程等你回答.*哪個版本？.*工作流程等你核准.*部署/);
assert.ok(!needsYou.includes('codex 等你核准'), 'one approval is not listed twice');
assert.equal(count('needsYou'), '5');

assert.match(column('running').textContent!, /claude12分/);
assert.equal(count('running'), '1', 'what only waits for the user is not running');

const inReview = column('inReview').textContent!;
assert.match(inReview, /codex 要求修改/);
assert.match(inReview, /等 codex, antigravity 審查/);
assert.match(inReview, /還有 5 項/);
assert.match(inReview, /無法讀取 Commit 狀態/);
assert.equal(count('inReview'), '8');

assert.match(column('passed').textContent!, /全部通過，可以推送commit c/);
assert.equal(count('passed'), '1');
assert.match(column('results').textContent!, /看板完成claude · 3小時/);

const lists = container.querySelector('.ui-board-lists')!;
assert.equal(lists.children.length, 2, 'a shared list is one card, other schedules another');
assert.match(lists.children[1].textContent!, /^報告每日彙整 · 下次執行/);
assert.match(lists.children[0].textContent!, /OneBrain, 報告.*3 \/ 8 完成.*1 項等你決定.*支援 bode.*下次執行/);
assert.ok(!container.textContent!.includes('安靜的群組'), 'a chat with nothing to show takes no room');

await act(async () => column('running').querySelector('button')!.click());
await act(async () => column('passed').querySelector('button')!.click());
assert.deepEqual(opened, [['OneBrain', 'p1'], ['報告', null]]);

// A failed refresh says so and keeps what was read before.
answer = () => new Response(JSON.stringify({ success: false, message: 'boom' }), { status: 500 });
const refresh = [...container.querySelectorAll('button')].find((el) => el.textContent === '重新整理')!;
await act(async () => refresh.click());
await settle();
assert.match(container.querySelector('[role="alert"]')!.textContent!, /看板更新失敗/);
assert.equal(count('inReview'), '8');
answer = good;
await act(async () => refresh.click());
await settle();
assert.equal(container.querySelector('[role="alert"]'), null);

// Coming back to the window refreshes; leaving the page stops.
const before = asked.length;
await act(async () => {
  document.dispatchEvent(new dom.window.Event('visibilitychange'));
});
await settle();
assert.equal(asked.length, before + 1);
await act(async () => root.unmount());
document.dispatchEvent(new dom.window.Event('visibilitychange'));
assert.equal(asked.length, before + 1);
assert.ok(asked.every((request) => request.startsWith('GET ')), 'the board changes nothing');

console.log('WorkBoardPage: PASS');
process.exit(0);
