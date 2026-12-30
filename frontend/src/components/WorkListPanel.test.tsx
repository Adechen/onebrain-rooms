// Run with: pnpm exec tsx src/components/WorkListPanel.test.tsx
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { JSDOM } from 'jsdom';
import React, { act } from 'react';

const dom = new JSDOM('<!doctype html><div id="root"></div>', { url: 'http://localhost' });
Object.assign(globalThis, {
  window: dom.window,
  document: dom.window.document,
  HTMLElement: dom.window.HTMLElement,
  localStorage: dom.window.localStorage,
  IS_REACT_ACT_ENVIRONMENT: true,
});

// Loaded after the DOM exists: React checks for one when it is imported.
const { createRoot } = await import('react-dom/client');

const item = (line: number, status: string, text: string) => ({ line, status, text, nested: false });
let list: Record<string, unknown> = {
  path: null,
  file: '/work/TODO.md',
  items: [item(1, 'done', '輸入 `tf`'), item(2, 'doing', 'bode'), item(3, 'blocked', '圖要放哪裡')],
  modified_at: '2026-12-30T05:00:00Z',
  problem: null,
};
const sent: { method: string; url: string; body: Record<string, unknown> }[] = [];
globalThis.fetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
  const url = String(input);
  const method = init?.method ?? 'GET';
  if (method !== 'GET') sent.push({ method, url, body: JSON.parse(String(init?.body)) });
  const data = url.endsWith('/work-list')
    ? list
    : url.endsWith('/preview')
      ? { times: ['2026-12-30T06:00:00Z'] }
      : url.endsWith('/schedules') && method === 'GET'
        ? []
        : {};
  return new Response(JSON.stringify({ success: true, data }), {
    headers: { 'Content-Type': 'application/json' },
  });
}) as typeof fetch;

const { WorkspaceContext } = await import('@/context/WorkspaceContext');
const { SchedulesSheet } = await import('./SchedulesSheet');

const texts = JSON.parse(readFileSync('src/locales/zh-TW/common.json', 'utf8')) as Record<string, string>;
const value = {
  locale: 'zh-TW',
  members: [{ name: '@claude' }],
  showToast: () => undefined,
  t: (key: string, params: Record<string, string | number> = {}) => {
    assert.ok(texts[key], `missing text: ${key}`);
    return texts[key].replace(/\{(\w+)\}/g, (_, name: string) => String(params[name]));
  },
} as unknown as React.ComponentProps<typeof WorkspaceContext.Provider>['value'];

const settle = async (ms = 0) => {
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, ms));
  });
};
const container = document.getElementById('root')!;
const button = (label: string) => {
  const found = [...container.querySelectorAll('button')].find((el) => el.textContent === label);
  assert.ok(found, `no button: ${label}`);
  return found;
};
const click = async (label: string) => {
  await act(async () => button(label).click());
  await settle(10);
};

const root = createRoot(container);
await act(async () =>
  root.render(
    <WorkspaceContext.Provider value={value}>
      <SchedulesSheet sessionId="s1" onClose={() => undefined} />
    </WorkspaceContext.Provider>,
  ),
);
await settle(10);

const panel = () => container.querySelector('.ui-work-list')!;
assert.match(panel().textContent!, /1 \/ 3 完成 · 1 項等你決定/);
assert.match(panel().textContent!, /輸入 tf/);
assert.equal(panel().querySelectorAll('li').length, 3);

// A schedule written by hand names no list, so it cannot be tied to one.
await click('新建定時任務');
assert.ok(!container.textContent!.includes('自動暫停'));
await click('取消');

// The list is switched while the form is open: message and check stay on the
// file the form was made for.
// Auto-advance only fills in the form; the user still saves it.
await click('設定自動推進');
assert.equal(sent.filter((request) => !request.url.endsWith('/preview')).length, 0);
list = { ...list, path: '/work/B.md', file: '/work/B.md' };
await click('更換檔案');
await act(async () => container.querySelector<HTMLFormElement>('form.ui-work-list-file')!.requestSubmit());
await settle(300);
assert.match(panel().textContent!, /B\.md/);
sent.length = 0;
await click('儲存');
const created = sent.find((request) => request.url.endsWith('/sessions/s1/schedules'))!;
assert.equal(created.method, 'POST');
assert.equal(created.body.work_list_file, '/work/TODO.md');
assert.equal(created.body.every_seconds, 3600);
assert.equal(created.body.misfire, 'skip');
assert.match(String(created.body.prompt), /^@claude 讀 \/work\/TODO\.md，/);

// A missing file says so and offers no auto-advance.
list = { path: 'plan.md', file: '/work/plan.md', items: [], modified_at: null, problem: 'not_found' };
await click('更換檔案');
await click('儲存');
assert.deepEqual(sent.at(-1), {
  method: 'PUT',
  url: '/api/chat/sessions/s1/work-list',
  body: { path: '/work/B.md' },
});
assert.match(panel().textContent!, /還沒有這個檔案/);
assert.ok(!panel().textContent!.includes('設定自動推進'));

await act(async () => root.unmount());
console.log('WorkListPanel tests passed');
process.exit(0);
