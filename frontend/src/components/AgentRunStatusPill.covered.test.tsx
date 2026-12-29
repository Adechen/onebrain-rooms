import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { JSDOM } from 'jsdom';

const dom = new JSDOM('<!doctype html><div id="root"></div>', {
  pretendToBeVisual: true,
});
const { window } = dom;
let pending = new Map<number, FrameRequestCallback>();
let nextId = 0;
const requestFrame = (callback: FrameRequestCallback) => {
  pending.set(++nextId, callback);
  return nextId;
};
const cancelFrame = (id: number) => void pending.delete(id);
Object.assign(globalThis, {
  window,
  document: window.document,
  HTMLElement: window.HTMLElement,
  MutationObserver: window.MutationObserver,
  requestAnimationFrame: requestFrame,
  cancelAnimationFrame: cancelFrame,
  IS_REACT_ACT_ENVIRONMENT: true,
});
window.HTMLCanvasElement.prototype.getContext = (() =>
  new Proxy({}, { get: () => () => undefined, set: () => true })) as never;

/** Runs the frames asked for so far; true when the orb asked for another. */
const keepsDrawing = () => {
  const frames = [...pending.values()];
  pending = new Map();
  frames.forEach((frame) => frame(0));
  return pending.size > 0;
};

const { act } = await import('react');
const { createRoot } = await import('react-dom/client');
const { AgentRunStatusPill } = await import('./AgentRunStatusPill');

// The script the macOS shell runs, taken from its source so the two agree.
const shell = readFileSync(
  new URL('../../../src-tauri/src/macos_occlusion.rs', import.meta.url),
  'utf8',
);
const template = /const COVERED_SCRIPT: &str = "([^"]+)";/.exec(shell)?.[1];
assert.ok(template, 'the shell script was not found');
const setCovered = (covered: boolean) =>
  act(async () => {
    new Function(
      'document',
      'window',
      'Event',
      template.replace('COVERED', String(covered)),
    )(window.document, window, window.Event);
  });

const root = createRoot(window.document.getElementById('root')!);
await act(async () => root.render(<AgentRunStatusPill />));
assert.equal(keepsDrawing(), true, 'the orb moves while the window is seen');

await setCovered(true);
assert.equal(keepsDrawing(), false, 'the orb stops while covered');

await setCovered(false);
assert.equal(keepsDrawing(), true, 'the orb moves again once uncovered');

// CSS animations pause on the same attribute.
assert.ok(
  readFileSync(new URL('../index.css', import.meta.url), 'utf8').includes(
    'html[data-window-covered] *,',
  ),
);

await act(async () => root.unmount());
console.log('AgentRunStatusPill covered tests passed');
