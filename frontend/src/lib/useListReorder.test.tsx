// Run with: pnpm exec tsx src/lib/useListReorder.test.tsx
import assert from 'node:assert/strict';
import { JSDOM } from 'jsdom';
import React, { act, useState } from 'react';

const dom = new JSDOM('<!doctype html><div id="root"></div>', { url: 'http://localhost' });
Object.assign(globalThis, {
  window: dom.window,
  document: dom.window.document,
  HTMLElement: dom.window.HTMLElement,
  IS_REACT_ACT_ENVIRONMENT: true,
});
const { createRoot } = await import('react-dom/client');
const { applyOrder, moveId, useListReorder } = await import('./useListReorder');

const named = (ids: string) => [...ids].map((id) => ({ id }));
const text = (items: { id: string }[]) => items.map((item) => item.id).join('');
assert.deepEqual(moveId(['a', 'b', 'c'], 'c', 0), ['c', 'a', 'b']);
// Only the named items move, within their own places; unknown ids are skipped.
assert.equal(text(applyOrder(named('PabcX'), ['c', 'gone', 'a', 'b'])), 'PcabX');

const HEIGHT = 40;
let saved: string[][] = [];
let opened: string[] = [];
let disabled = false;
// P and Q are pinned, the rest is not.
const Harness = () => {
  const [items, setItems] = useState(named('PQabc'));
  const reorder = useListReorder({
    groups: [['P', 'Q'], items.map((item) => item.id).filter((id) => !'PQ'.includes(id))],
    disabled,
    onReorder: (ids) => {
      saved.push(ids);
      setItems((current) => applyOrder(current, ids));
    },
  });
  const shown = reorder.order ? applyOrder(items, reorder.order) : items;
  return (
    <div data-reorder-list>
      {shown.map((item) => (
        <button
          key={item.id}
          data-reorder-id={item.id}
          data-dragging={reorder.draggingId === item.id || undefined}
          onPointerDown={(event) => reorder.onPointerDown(item.id, event)}
          onKeyDown={(event) => reorder.onKeyDown(item.id, event)}
          onClick={() => opened.push(item.id)}
        >
          {item.id}
        </button>
      ))}
    </div>
  );
};

// Rows are stacked in document order, 40 px each.
dom.window.HTMLElement.prototype.getBoundingClientRect = function rect(this: HTMLElement) {
  const rows = [...document.querySelectorAll('[data-reorder-id]')];
  const index = rows.indexOf(this);
  const top = index < 0 ? 0 : index * HEIGHT;
  const height = index < 0 ? 1000 : HEIGHT;
  return { top, height, bottom: top + height } as DOMRect;
};

const container = document.getElementById('root')!;
const root = createRoot(container);
await act(async () => root.render(<Harness />));
const shown = () => container.textContent;
const row = (id: string) => container.querySelector<HTMLElement>(`[data-reorder-id="${id}"]`)!;
const fire = async (target: EventTarget, type: string, init: Record<string, unknown> = {}) => {
  const event = new dom.window.MouseEvent(type, { bubbles: true, cancelable: true, buttons: type === 'pointermove' ? 1 : 0, ...init });
  Object.assign(event, { pointerId: 1, pointerType: init.pointerType ?? 'mouse' });
  await act(async () => void target.dispatchEvent(event));
};
const settle = () => act(async () => new Promise((resolve) => setTimeout(resolve, 5)));
const release = async (id: string, clientY: number) => {
  await fire(window, 'pointerup', { clientY });
  // A busy computer can deliver the click late.
  await settle();
  await fire(row(id), 'click');
  await settle();
};

// Drag c above a: the list follows, saves once and does not open the chat.
await fire(row('c'), 'pointerdown', { clientY: 180 });
await fire(window, 'pointermove', { clientY: 90 });
assert.equal(shown(), 'PQcab');
assert.ok(row('c').dataset.dragging);
await release('c', 90);
assert.deepEqual(saved, [['c', 'a', 'b']]);
assert.deepEqual(opened, []);
assert.equal(shown(), 'PQcab');

// A press without moving still opens it.
await fire(row('a'), 'pointerdown', { clientY: 140 });
await fire(window, 'pointermove', { clientY: 143 });
await release('a', 143);
assert.deepEqual(opened, ['a']);
assert.equal(saved.length, 1);

// Dragged past the top, an unpinned chat stays below the pinned ones.
await fire(row('b'), 'pointerdown', { clientY: 180 });
await fire(window, 'pointermove', { clientY: 2 });
assert.equal(shown(), 'PQbca');
// Escape puts it back, and the later release does not open it.
const escape = new dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true });
await act(async () => void window.dispatchEvent(escape));
assert.equal(shown(), 'PQcab');
await release('b', 2);
assert.equal(saved.length, 1);
assert.deepEqual(opened, ['a']);

// After Escape the release may never arrive. Neither losing focus nor a move
// without a button may leave anything behind that eats the next click.
for (const lose of ['blur', 'pointercancel', 'pointermove']) {
  opened = [];
  await fire(row('b'), 'pointerdown', { clientY: 180 });
  await fire(window, 'pointermove', { clientY: 90 });
  await act(async () => void window.dispatchEvent(new dom.window.KeyboardEvent('keydown', { key: 'Escape', bubbles: true })));
  await fire(window, 'pointermove', { clientY: 95 });
  assert.equal(shown(), 'PQcab', 'a cancelled drag stays cancelled');
  await fire(window, lose, { buttons: 0 });
  await fire(window, 'pointerup');
  await fire(row('b'), 'click');
  assert.deepEqual(opened, ['b'], lose);
}
assert.equal(saved.length, 1);

// A finger scrolls, and the right button opens the menu.
for (const init of [{ pointerType: 'touch' }, { button: 2 }, { ctrlKey: true }]) {
  await fire(row('b'), 'pointerdown', { clientY: 180, ...init });
  await fire(window, 'pointermove', { clientY: 90, ...init });
  assert.equal(shown(), 'PQcab');
  await fire(window, 'pointerup', { clientY: 90, ...init });
}

// Alt+Up/Down moves one place and stops at the end of the group.
const press = (id: string, key: string) =>
  act(async () => void row(id).dispatchEvent(new dom.window.KeyboardEvent('keydown', { key, altKey: true, bubbles: true })));
await press('a', 'ArrowUp');
await settle();
assert.equal(shown(), 'PQacb');
assert.equal(document.activeElement, row('a'));
await press('a', 'ArrowUp');
assert.equal(shown(), 'PQacb');

// While searching, dragging is off.
disabled = true;
await act(async () => root.render(<Harness key="off" />));
await fire(row('c'), 'pointerdown', { clientY: 180 });
await fire(window, 'pointermove', { clientY: 90 });
assert.equal(shown(), 'PQabc');

await act(async () => root.unmount());
console.log('useListReorder tests passed');
process.exit(0);
