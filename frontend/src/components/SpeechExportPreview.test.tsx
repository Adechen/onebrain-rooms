// Run with: pnpm exec tsx src/components/SpeechExportPreview.test.tsx
// Nothing here plays sound: play and pause are stubs.
import assert from 'node:assert/strict';
import { JSDOM } from 'jsdom';
import React, { act } from 'react';
import { createRoot } from 'react-dom/client';

const dom = new JSDOM('<!doctype html><div id="root"></div>', { url: 'http://localhost' });
Object.assign(globalThis, {
  window: dom.window,
  document: dom.window.document,
  HTMLElement: dom.window.HTMLElement,
  IS_REACT_ACT_ENVIRONMENT: true,
});
const paused: HTMLMediaElement[] = [];
dom.window.HTMLMediaElement.prototype.pause = function (this: HTMLMediaElement) {
  paused.push(this);
};
dom.window.HTMLMediaElement.prototype.play = async function () {};

const { SpeechExportPreview } = await import('./SpeechExportPreview');
const container = document.getElementById('root')!;
const root = createRoot(container);
const render = (muted: boolean) =>
  act(async () => root.render(<SpeechExportPreview url="blob:x" muted={muted} mutedLabel="靜音中" />));

// Muted: no player at all, only the note.
await render(true);
assert.equal(container.querySelector('audio'), null);
assert.equal(container.textContent, '靜音中');

// Sound on: a player for the file.
await render(false);
const player = container.querySelector('audio');
assert.ok(player);
assert.equal(player.getAttribute('src'), 'blob:x');
assert.equal(paused.length, 0);

// Muting while it plays: paused at once, and the player goes away.
await render(true);
assert.deepEqual(paused, [player]);
assert.equal(container.querySelector('audio'), null);

// Leaving the page also stops it.
await render(false);
const again = container.querySelector('audio')!;
await act(async () => root.unmount());
assert.equal(paused.at(-1), again);

console.log('SpeechExportPreview tests passed');
