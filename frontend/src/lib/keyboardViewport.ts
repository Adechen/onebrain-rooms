/**
 * Phones: keep the app inside the part of the screen the keyboard leaves
 * free, like a native chat app. The header stays at the top, the composer
 * sits right above the keyboard, and only the messages scroll.
 *
 * Mobile browsers (iOS in particular, Chrome on iPhone included) do not
 * shrink the page for the keyboard: they slide the whole page up under it,
 * so the header leaves the screen and the page shifts around while typing.
 * `visualViewport` reports the visible part instead; the app frame is sized
 * and moved to match it (`--ot-vv-height`, `--ot-vv-top` in index.css).
 */

const root = () => document.documentElement;

/** The visible area, as CSS: its height, and how far the browser slid the page. */
export const visibleViewport = (viewport: {
  height: number;
  offsetTop: number;
}) => ({
  height: `${Math.round(viewport.height)}px`,
  top: `${Math.max(0, Math.round(viewport.offsetTop))}px`,
});

export const installKeyboardViewport = () => {
  const viewport = window.visualViewport;
  const touch = window.matchMedia?.('(pointer: coarse)').matches;
  // Desktop windows and the Mac app have no on-screen keyboard.
  if (!viewport || !touch || '__TAURI__' in window) return;

  root().dataset.keyboardViewport = 'on';
  let frame = 0;
  const update = () => {
    window.cancelAnimationFrame(frame);
    frame = window.requestAnimationFrame(() => {
      const { height, top } = visibleViewport(viewport);
      root().style.setProperty('--ot-vv-height', height);
      root().style.setProperty('--ot-vv-top', top);
    });
  };
  update();
  viewport.addEventListener('resize', update);
  viewport.addEventListener('scroll', update);
  // When the keyboard closes, iOS can leave the page scrolled; put it back.
  window.addEventListener('focusout', () => {
    window.setTimeout(() => {
      const active = document.activeElement;
      const typing =
        active instanceof HTMLElement &&
        (active.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(active.tagName));
      if (!typing && (window.scrollY !== 0 || window.scrollX !== 0)) {
        window.scrollTo(0, 0);
      }
      update();
    }, 50);
  });
};
