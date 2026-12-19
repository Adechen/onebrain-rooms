// OneBrain has one layout, paper; paint its colours before the app loads so
// nothing flashes. Mirrors resolvePaperScheme in workspaceContextUtils.ts.
// Kept out of index.html so the page CSP can forbid inline scripts.
(() => {
  let preference = 'paper';
  try {
    preference = localStorage.getItem('openteams-theme-preference') || 'paper';
  } catch {
    // Storage may be disabled.
  }
  const systemDark =
    !!window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches;
  const dark = preference === 'dark' || (preference === 'system' && systemDark);
  try {
    const lang = localStorage.getItem('openteams-html-lang');
    if (lang) document.documentElement.lang = lang;
  } catch {
    // Storage may be disabled.
  }
  document.body.dataset.mode = 'paper';
  document.body.dataset.paperScheme = dark ? 'dark' : 'light';
  const canvas = dark ? '#161514' : '#fbfaf7';
  document.documentElement.style.backgroundColor = canvas;
  // The phone's status bar takes this color.
  document.querySelector('meta[name="theme-color"]')?.setAttribute('content', canvas);
  document.documentElement.style.colorScheme = dark ? 'dark' : 'light';
})();
