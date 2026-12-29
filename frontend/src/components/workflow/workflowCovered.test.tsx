import assert from 'node:assert/strict';
import { registerHooks } from 'node:module';
import { JSDOM } from 'jsdom';

// The cards import a stylesheet, which Node cannot load.
registerHooks({
  load(url, context, nextLoad) {
    if (url.endsWith('.css')) return { format: 'module', source: '', shortCircuit: true };
    return nextLoad(url, context);
  },
});

const dom = new JSDOM('<!doctype html><div id="root"></div>', {
  pretendToBeVisual: true,
  url: 'http://localhost/',
});
const { window } = dom;
const globals = {
  window,
  document: window.document,
  localStorage: window.localStorage,
  HTMLElement: window.HTMLElement,
  SVGElement: window.SVGElement,
  Element: window.Element,
  Node: window.Node,
  MutationObserver: window.MutationObserver,
  requestAnimationFrame: window.requestAnimationFrame.bind(window),
  cancelAnimationFrame: window.cancelAnimationFrame.bind(window),
  IS_REACT_ACT_ENVIRONMENT: true,
};
for (const [key, value] of Object.entries(globals)) {
  Object.defineProperty(globalThis, key, {
    value,
    configurable: true,
    writable: true,
  });
}

const { act } = await import('react');
const { createRoot } = await import('react-dom/client');
const { GeneratingPlanAnimation } = await import('./ChatWorkflowCard');
const { RunningStepBar } = await import('./WorkflowGraphBoard');

const setCovered = (covered: boolean) =>
  act(async () => {
    window.document.documentElement.toggleAttribute(
      'data-window-covered',
      covered,
    );
    window.dispatchEvent(new window.Event('onebrain:window-covered'));
  });

const container = window.document.getElementById('root')!;
const root = createRoot(container);
await act(async () =>
  root.render(
    <>
      <GeneratingPlanAnimation label="Planning" />
      <RunningStepBar />
    </>,
  ),
);
const planDrawings = () => container.querySelectorAll('svg').length;
const stepBars = () => container.querySelectorAll('.overflow-hidden').length;

assert.equal(planDrawings(), 2);
assert.equal(stepBars(), 1);

await setCovered(true);
assert.equal(planDrawings(), 0, 'the plan animation is gone while covered');
assert.equal(stepBars(), 0, 'the step bar is gone while covered');
assert.ok(container.querySelector('.h-28'), 'the height is kept');
assert.ok(container.textContent?.includes('Planning...'));

await setCovered(false);
assert.equal(planDrawings(), 2, 'the plan animation is back');
assert.equal(stepBars(), 1, 'the step bar is back');

await act(async () => root.unmount());
console.log('workflow covered tests passed');
process.exit(0);
