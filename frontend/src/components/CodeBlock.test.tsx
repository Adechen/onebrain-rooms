import assert from 'node:assert/strict';
import { JSDOM } from 'jsdom';

const dom = new JSDOM('<!doctype html><html><body><div id="root"></div></body></html>', {
  url: 'http://localhost',
});
let clipboard: string[] = [];
let clipboardWorks = true;
Object.defineProperty(dom.window.navigator, 'clipboard', {
  value: {
    writeText: async (text: string) => {
      if (!clipboardWorks) throw new Error('denied');
      clipboard.push(text);
    },
  },
});
Object.defineProperties(globalThis, {
  window: { value: dom.window, configurable: true },
  document: { value: dom.window.document, configurable: true },
  navigator: { value: dom.window.navigator, configurable: true },
  HTMLElement: { value: dom.window.HTMLElement, configurable: true },
});
(globalThis as typeof globalThis & { IS_REACT_ACT_ENVIRONMENT: boolean })
  .IS_REACT_ACT_ENVIRONMENT = true;

const React = await import('react');
const { act } = React;
const { createRoot } = await import('react-dom/client');
const { AgentMarkdown } = await import('./AgentMarkdown');

const container = document.querySelector<HTMLDivElement>('#root');
assert.ok(container);
const root = createRoot(container);
let parentEvents = 0;
const render = (content: string, source = false) =>
  act(async () => {
    root.render(
      <div onClick={() => { parentEvents += 1; }} onKeyDown={() => { parentEvents += 1; }}>
        <AgentMarkdown content={content} source={source} />
      </div>,
    );
  });
const buttons = () => Array.from(container.querySelectorAll('button'));
const click = (button: Element) =>
  act(async () => {
    button.dispatchEvent(new dom.window.MouseEvent('click', { bubbles: true }));
  });
const statuses = () =>
  Array.from(container.querySelectorAll('[role="status"]')).map((item) => item.textContent);

// One button per block; inline code has none. Each copies its own block as
// written, without the final line break and without the button's own text.
await render('先跑 `ls`：\n\n```bash\ncd app\n\n  npm test -- "**（a）**b"\n```\n\n再跑：\n\n```\ngit status\n```');
assert.equal(buttons().length, 2);
assert.equal(buttons()[0].getAttribute('aria-label'), 'Copy contents');
await click(buttons()[0]);
assert.deepEqual(statuses(), ['Copied', '']);
await click(buttons()[1]);
await click(buttons()[0]);
const first = 'cd app\n\n  npm test -- "**（a）**b"';
assert.deepEqual(clipboard, [first, 'git status', first]);

// The text around it that opens an editor does not see the button being used.
await act(async () => {
  buttons()[0].dispatchEvent(new dom.window.KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
});
assert.equal(parentEvents, 0);

// The result goes away by itself.
await act(async () => {
  await new Promise((resolve) => setTimeout(resolve, 2100));
});
assert.deepEqual(statuses(), ['', '']);

// An indented block is copied without the marks added for CJK emphasis.
clipboard = [];
await render('    echo "**（a）**b"\n', true);
await click(buttons()[0]);
assert.deepEqual(clipboard, ['echo "**（a）**b"']);

// A refused copy says so.
clipboardWorks = false;
await click(buttons()[0]);
assert.deepEqual(statuses(), ['Could not copy']);

await act(async () => root.unmount());
console.log('code block tests passed');
