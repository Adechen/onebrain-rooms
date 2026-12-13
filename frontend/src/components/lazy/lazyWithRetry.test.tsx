import assert from 'node:assert/strict';
import React, { act } from 'react';
import { createRoot } from 'react-dom/client';
import { JSDOM } from 'jsdom';
import { lazyWithRetry } from './lazyWithRetry';

const dom = new JSDOM('<!doctype html><div id="root"></div>');
Object.assign(globalThis, {
  window: dom.window,
  document: dom.window.document,
  IS_REACT_ACT_ENVIRONMENT: true,
});
console.error = () => {};

const flush = async () => {
  for (let i = 0; i < 5; i += 1) {
    await act(async () => {
      await new Promise((resolve) => setTimeout(resolve, 0));
    });
  }
};

// The first import fails (offline); retry imports again and shows the view.
let loads = 0;
const View = lazyWithRetry<{ name: string }>(
  async () => {
    loads += 1;
    if (loads === 1) throw new Error('chunk failed');
    return ({ name }) => <p id="view">hello {name}</p>;
  },
  ({ retry, viewProps }) => (
    <button id="retry" onClick={retry}>
      retry {viewProps.name}
    </button>
  ),
);

const container = document.getElementById('root')!;
const root = createRoot(container);
await act(async () => {
  root.render(
    <div>
      <span id="rest">rest of the app</span>
      <View name="ade" />
    </div>,
  );
});
await flush();
// The failure stays inside the view: the rest of the app is still there.
assert.equal(document.getElementById('rest')?.textContent, 'rest of the app');
assert.equal(document.getElementById('retry')?.textContent, 'retry ade');
assert.equal(loads, 1);
// Nothing retries on its own.
await flush();
assert.equal(loads, 1);

await act(async () => {
  (document.getElementById('retry') as HTMLButtonElement).click();
});
await flush();
assert.equal(loads, 2);
assert.equal(document.getElementById('view')?.textContent, 'hello ade');

// A loaded view is not imported again when mounted elsewhere.
await act(async () => {
  root.render(<View name="again" />);
});
await flush();
assert.equal(loads, 2);
assert.equal(document.getElementById('view')?.textContent, 'hello again');

await act(async () => root.unmount());
console.log('lazyWithRetry tests passed');
process.exit(0);
