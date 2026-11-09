// The single-file build (shared as a page) takes the same fonts from Google Fonts instead of
// inlining every CJK subset; vite.config.ts swaps this module in for ./fonts.
const href =
  'https://fonts.googleapis.com/css2?family=IBM+Plex+Mono:wght@400;600&family=IBM+Plex+Sans+Condensed:wght@400;600' +
  '&family=Bungee&family=Silkscreen:wght@400;700&family=Fredoka:wght@500;700&family=ZCOOL+KuaiLe' +
  '&family=Noto+Sans+SC:wght@500;700&display=swap';
const link = document.createElement('link');
link.rel = 'stylesheet';
link.href = href;
document.head.append(link);
export {};
