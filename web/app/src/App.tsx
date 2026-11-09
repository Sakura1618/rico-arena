import { useEffect } from 'react';
import { ErrorBoundary } from './components/ErrorBoundary';
import { League } from './pages/League';
import { Play } from './pages/Play';
import { ReplayPage } from './pages/Replay';
import { Training } from './pages/Training';
import { THEMES } from './render/themes';
import type { ThemeName } from './render/types';
import { cycleTheme, setTheme, useRoute, useServer, useTheme, type Route } from './state';

const TABS: { route: Route; label: string }[] = [
  { route: 'play', label: '对战' },
  { route: 'replay', label: '回放' },
  { route: 'league', label: '联赛' },
  { route: 'training', label: '训练' },
];

export function ThemeSelect() {
  const t = useTheme();
  return (
    <label className="inline" title="T 键切换">
      主题
      <select id="theme" value={t} onChange={(e) => { setTheme(e.target.value as ThemeName); e.target.blur(); }}>
        {THEMES.map((x) => (
          <option key={x.name} value={x.name}>
            {x.label}
          </option>
        ))}
      </select>
    </label>
  );
}

export function App() {
  const route = useRoute();
  const info = useServer();
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const t = e.target;
      if (t instanceof HTMLInputElement || t instanceof HTMLTextAreaElement) return;
      if (e.code === 'KeyT' && !e.repeat && !e.ctrlKey && !e.metaKey && !e.altKey) cycleTheme();
    };
    addEventListener('keydown', onKey);
    return () => removeEventListener('keydown', onKey);
  }, []);
  useEffect(() => {
    document.title = `RicoArena · ${TABS.find((x) => x.route === route)!.label}`;
  }, [route]);
  return (
    <div className="app">
      <header className="top">
        <div className="brand">
          <h1>RicoArena</h1>
          <small>跳弹竞技场</small>
        </div>
        <nav className="tabs" aria-label="功能区">
          {TABS.map((x) => (
            <a key={x.route} href={`#${x.route}`} aria-current={x.route === route ? 'page' : undefined}>
              {x.label}
            </a>
          ))}
        </nav>
        <div className="spacer" />
        <div className="tools">
          <ThemeSelect />
          <span className="status-dot" data-on={!!info} title={info ? `${info.name} ${info.version}，数据目录 ${info.dataDir}` : '没有连上本地服务：对战和回放照常可用'}>
            {info ? '本地服务' : '离线'}
          </span>
        </div>
      </header>
      <main>
        <ErrorBoundary name={route}>
        {route === 'play' && <Play />}
        {route === 'replay' && <ReplayPage />}
        {route === 'league' && <League />}
        {route === 'training' && <Training />}
        </ErrorBoundary>
      </main>
    </div>
  );
}
