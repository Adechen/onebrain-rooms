/**
 * The phone's status bar (and Safari's toolbar) takes `<meta name="theme-color">`.
 * Set it with the theme's canvas, never from what is on screen: an overlay or a
 * color transition would leave the bar on the wrong color. boot.js does the
 * same before the app loads.
 */
export const setThemeColor = (color: string) => {
  document.querySelector('meta[name="theme-color"]')?.setAttribute('content', color);
};
