import assert from 'node:assert/strict';
import { createTallestTracker, isKeyboardOpen, isPinchZoomed, keyboardViewportTop, visibleViewport } from './keyboardViewport';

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
assert.equal(isKeyboardOpen(430, 760, true), true);
assert.equal(isKeyboardOpen(700, 760, true), false);
assert.equal(isKeyboardOpen(760, 760, true), false);
// Nothing to type in: not the keyboard, whatever the height.
assert.equal(isKeyboardOpen(430, 760, false), false);

// The yardstick is the tallest height seen at this width, so it holds when
// the page itself shrinks with the keyboard (iOS Safari's innerHeight).
const tallest = createTallestTracker();
assert.equal(tallest(390, 760), 760);
assert.equal(tallest(390, 430), 760);
assert.equal(tallest(390, 700), 760);
// Rotated: start over at the new width.
assert.equal(tallest(844, 300), 300);
assert.equal(tallest(844, 350), 350);

console.log('keyboardViewport tests passed');
