import { useSyncExternalStore } from 'react';

/**
 * Whether other windows fully cover the desktop app, set by the macOS shell
 * (`src-tauri/src/macos_occlusion.rs`). The shell keeps a covered page running,
 * so `document.visibilityState` stays "visible"; endless animations pause on
 * this instead, to save power. Always false in a browser.
 */
const ATTRIBUTE = 'data-window-covered';
const EVENT = 'onebrain:window-covered';

export const isWindowCovered = (): boolean =>
  typeof document !== 'undefined' &&
  document.documentElement.hasAttribute(ATTRIBUTE);

export const subscribeWindowCovered = (listener: () => void): (() => void) => {
  window.addEventListener(EVENT, listener);
  return () => window.removeEventListener(EVENT, listener);
};

export const useWindowCovered = (): boolean =>
  useSyncExternalStore(subscribeWindowCovered, isWindowCovered, () => false);
