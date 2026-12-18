import assert from 'node:assert/strict';
import { isKeyboardOpen, isPinchZoomed, keyboardViewportTop, visibleViewport } from './keyboardViewport';

// Keyboard closed: the whole screen, not moved.
assert.deepEqual(visibleViewport({ height: 844, offsetTop: 0 }), {
  height: '844px',
  top: '0px',
  topPx: 0,
});

// Keyboard open, page slid up by the browser: the frame follows it.
assert.deepEqual(visibleViewport({ height: 503.4, offsetTop: 340.6 }), {
  height: '503px',
  top: '341px',
  topPx: 341,
});

// iOS overscroll can report a negative offset for a moment: never above the top.
assert.deepEqual(visibleViewport({ height: 844, offsetTop: -12 }), {
  height: '844px',
  top: '0px',
  topPx: 0,
});

// Pinch zoom is told apart from the keyboard, so the frame is left alone.
assert.equal(isPinchZoomed({ scale: 2 }), true);
assert.equal(isPinchZoomed({ scale: 1 }), false);
assert.equal(isPinchZoomed({ scale: 1.005 }), false);
assert.equal(isPinchZoomed({}), false);

// Outside a phone nothing is installed, so overlays subtract nothing.
assert.equal(keyboardViewportTop(), 0);

// The keyboard, not an address bar showing or hiding, compacts the header.
assert.equal(isKeyboardOpen(430, 760), true);
assert.equal(isKeyboardOpen(700, 760), false);
assert.equal(isKeyboardOpen(760, 760), false);

console.log('keyboardViewport tests passed');
