import assert from 'node:assert/strict';
import { visibleViewport } from './keyboardViewport';

// Keyboard closed: the whole screen, not moved.
assert.deepEqual(visibleViewport({ height: 844, offsetTop: 0 }), {
  height: '844px',
  top: '0px',
});

// Keyboard open, page slid up by the browser: the frame follows it.
assert.deepEqual(visibleViewport({ height: 503.4, offsetTop: 340.6 }), {
  height: '503px',
  top: '341px',
});

// iOS overscroll can report a negative offset for a moment: never above the top.
assert.deepEqual(visibleViewport({ height: 844, offsetTop: -12 }), {
  height: '844px',
  top: '0px',
});

console.log('keyboardViewport tests passed');
