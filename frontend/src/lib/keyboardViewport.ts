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

/** How far down the app frame sits right now (`--ot-vv-top`), in px. */
let frameTop = 0;

/**
 * Overlays placed in the app's portal root at `getBoundingClientRect()`
 * coordinates must subtract this: the root moves with the frame, while the
 * rectangles are measured from the top of the page.
 */
export const keyboardViewportTop = () => frameTop;

/** Pinch-zoomed in: the visible area is a magnified part of the page. */
export const isPinchZoomed = (viewport: { scale?: number }) => (viewport.scale ?? 1) > 1.01;

/** The visible area, as CSS: its height, and how far the browser slid the page. */
export const visibleViewport = (viewport: {
  height: number;
  offsetTop: number;
}) => {
  const top = Math.max(0, Math.round(viewport.offsetTop));
  return { height: `${Math.round(viewport.height)}px`, top: `${top}px`, topPx: top };
};

/**
 * Whether the on-screen keyboard is up: a text field has focus and the
 * visible area is much shorter than the tallest it has been at this width
 * (an address bar alone takes far less than 120px). The page height cannot
 * be the yardstick: iOS Safari shrinks `innerHeight` with the keyboard too.
 */
export const isKeyboardOpen = (
  visibleHeight: number,
  tallestHeight: number,
  typing: boolean,
) => typing && tallestHeight - visibleHeight > 120;

/** The tallest visible height per width; rotating starts over. */
export const createTallestTracker = () => {
  let width = -1;
  let tallest = 0;
  return (visibleWidth: number, visibleHeight: number) => {
    if (Math.round(visibleWidth) !== width) {
      width = Math.round(visibleWidth);
      tallest = 0;
    }
    tallest = Math.max(tallest, visibleHeight);
    return tallest;
  };
};

const typingInField = () => {
  const active = document.activeElement;
  return (
    active instanceof HTMLElement &&
    (active.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(active.tagName))
  );
};

/** `#vv` in the address: show the measurements, to diagnose a phone browser. */
const showReadout = (viewport: VisualViewport) => {
  let readout = document.getElementById('ot-vv-readout');
  if (!readout) {
    readout = document.createElement('div');
    readout.id = 'ot-vv-readout';
    readout.style.cssText =
      'position:fixed;left:4px;top:4px;z-index:99999;padding:2px 6px;border-radius:4px;background:rgba(0,0,0,.75);color:#0f0;font:11px/1.4 monospace;pointer-events:none;white-space:pre';
    document.body.appendChild(readout);
  }
  // Follow the visible area down when the browser slides the page for the keyboard.
  readout.style.top = `${4 + Math.max(0, Math.round(viewport.offsetTop))}px`;
  readout.textContent = `vv ${Math.round(viewport.height)} top ${Math.round(viewport.offsetTop)} scale ${viewport.scale.toFixed(2)}\ninner ${window.innerHeight} client ${document.documentElement.clientHeight} scrollY ${Math.round(window.scrollY)}`;
};

export const installKeyboardViewport = () => {
  const viewport = window.visualViewport;
  const touch = window.matchMedia?.('(pointer: coarse)').matches;
  // Desktop windows and the Mac app have no on-screen keyboard.
  if (!viewport || !touch || '__TAURI__' in window) return;

  root().dataset.keyboardViewport = 'on';
  const tallest = createTallestTracker();
  let frame = 0;
  const update = () => {
    window.cancelAnimationFrame(frame);
    frame = window.requestAnimationFrame(() => {
      // While pinch-zoomed, keep the frame as it was, so the page can be
      // panned around instead of squeezed into the magnified area.
      if (isPinchZoomed(viewport)) return;
      const { height, top, topPx } = visibleViewport(viewport);
      root().style.setProperty('--ot-vv-height', height);
      root().style.setProperty('--ot-vv-top', top);
      frameTop = topPx;
      // Typing: the chat header shrinks to its title so the composer fits.
      const tallestHeight = tallest(viewport.width, viewport.height);
      if (isKeyboardOpen(viewport.height, tallestHeight, typingInField())) {
        root().dataset.keyboardOpen = 'on';
      } else {
        delete root().dataset.keyboardOpen;
      }
      if (window.location.hash === '#vv') showReadout(viewport);
    });
  };
  update();
  viewport.addEventListener('resize', update);
  viewport.addEventListener('scroll', update);
  // When the keyboard closes, iOS can leave the page scrolled; put it back.
  window.addEventListener('focusin', update);
  window.addEventListener('focusout', () => {
    window.setTimeout(() => {
      if (!typingInField() && (window.scrollY !== 0 || window.scrollX !== 0)) {
        window.scrollTo(0, 0);
      }
      update();
    }, 50);
  });
};
