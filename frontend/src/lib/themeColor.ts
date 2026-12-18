/**
 * The phone's status bar (and Safari's toolbar) takes `<meta name="theme-color">`.
 * Keep it the color of the app's top edge, so a Home Screen OneBrain in a
 * dark theme does not sit under a white status bar.
 */

const TRANSPARENT = /^(transparent|rgba\(\s*0\s*,\s*0\s*,\s*0\s*,\s*0\s*\))$/i;

/** The first opaque background going up from `element`, or `null`. */
export const opaqueBackground = (
  element: Element | null,
  backgroundOf: (element: Element) => string,
): string | null => {
  for (let current = element; current; current = current.parentElement) {
    const color = backgroundOf(current).trim();
    if (color && !TRANSPARENT.test(color)) return color;
  }
  return null;
};

export const installThemeColor = () => {
  let meta = document.querySelector<HTMLMetaElement>('meta[name="theme-color"]');
  if (!meta) {
    meta = document.createElement('meta');
    meta.name = 'theme-color';
    document.head.appendChild(meta);
  }
  const target = meta;
  let frame = 0;
  const update = () => {
    window.cancelAnimationFrame(frame);
    frame = window.requestAnimationFrame(() => {
      const top = document.elementFromPoint(window.innerWidth / 2, 1);
      const color =
        opaqueBackground(top, (element) => getComputedStyle(element).backgroundColor) ??
        getComputedStyle(document.body).getPropertyValue('--canvas').trim();
      if (color && target.content !== color) target.content = color;
    });
  };
  // Theme switches change these attributes; the first paint settles later.
  const observer = new MutationObserver(update);
  observer.observe(document.body, { attributes: true, attributeFilter: ['data-mode', 'data-paper-scheme', 'class'] });
  observer.observe(document.documentElement, { attributes: true, attributeFilter: ['class', 'data-theme'] });
  window.addEventListener('resize', update);
  document.addEventListener('visibilitychange', update);
  update();
  window.setTimeout(update, 1000);
};
