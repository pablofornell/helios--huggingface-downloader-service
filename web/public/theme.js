// Runs before the first paint, so the page never flashes the wrong theme.
// External file on purpose: the CSP forbids inline scripts.
(function () {
  var choice = null;
  try {
    choice = localStorage.getItem('hgds.theme');
  } catch (e) {
    // Storage can be blocked. The system theme is the fallback.
  }
  var dark =
    choice === 'dark' ||
    (choice !== 'light' && window.matchMedia('(prefers-color-scheme: dark)').matches);
  document.documentElement.dataset.theme = dark ? 'dark' : 'light';
  var meta = document.querySelector('meta[name="theme-color"]');
  if (meta) meta.setAttribute('content', dark ? '#0b0f17' : '#ffffff');
})();
