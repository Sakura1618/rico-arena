// App-wide state: the theme, whether the local server is up, and this session's replays.
import { useEffect, useState, useSyncExternalStore } from 'react';
import { api, Live, type ServerInfo } from './api/client';
import type { RoundReplay } from './kernel/game';
import type { ThemeName } from './render/types';

const STORE = 'rico-arena';

function load(): Record<string, unknown> {
  try {
    return JSON.parse(localStorage.getItem(STORE) || '{}') || {};
  } catch {
    return {};
  }
}
export function remember(v: Record<string, unknown>): void {
  try {
    localStorage.setItem(STORE, JSON.stringify({ ...load(), ...v }));
  } catch {
    /* storage unavailable */
  }
}
export const recalled = load();

// ---- a tiny observable ----------------------------------------------------------------------
function observable<T>(initial: T) {
  let value = initial;
  const subs = new Set<() => void>();
  return {
    get: () => value,
    set(v: T) {
      value = v;
      for (const s of subs) s();
    },
    subscribe(f: () => void) {
      subs.add(f);
      return () => subs.delete(f);
    },
  };
}
const use = <T,>(o: ReturnType<typeof observable<T>>) => useSyncExternalStore(o.subscribe, o.get, o.get);

// ---- theme ----------------------------------------------------------------------------------
const THEME_NAMES: ThemeName[] = ['blueprint', 'neon', 'diorama'];
const initialTheme = (THEME_NAMES as string[]).includes(recalled.theme as string) ? (recalled.theme as ThemeName) : 'blueprint';
export const theme = observable<ThemeName>(initialTheme);
document.documentElement.dataset.theme = initialTheme;
export function setTheme(t: ThemeName): void {
  document.documentElement.dataset.theme = t;
  remember({ theme: t });
  theme.set(t);
}
export const cycleTheme = () => setTheme(THEME_NAMES[(THEME_NAMES.indexOf(theme.get()) + 1) % THEME_NAMES.length]);
export const useTheme = () => use(theme);

// ---- the local server -------------------------------------------------------------------------
export const server = observable<ServerInfo | null>(null);
let live: Live | null = null;
export function liveChannel(): Live | null {
  return live;
}
async function probe() {
  const ctl = new AbortController();
  const t = setTimeout(() => ctl.abort(), 1500);
  try {
    const info = await api.info(ctl.signal);
    if (!server.get()) {
      server.set(info);
      live ??= new Live();
    }
  } catch {
    if (server.get()) server.set(null);
  } finally {
    clearTimeout(t);
  }
}
/** The single-file build, shared as a page without the server. */
export const STANDALONE = import.meta.env.MODE === 'single';
// served from a file or as a shared page there is no server to find
if (location.protocol.startsWith('http') && !STANDALONE) {
  void probe();
  setInterval(probe, 10_000);
}
export const useServer = () => use(server);

// ---- replays of this session ------------------------------------------------------------------
export interface SessionReplay extends RoundReplay {
  name: string;
  savedAs?: string;
}
export const sessionReplays = observable<SessionReplay[]>([]);
export function addSessionReplay(r: RoundReplay): SessionReplay {
  const d = new Date(r.at);
  const p = (n: number) => String(n).padStart(2, '0');
  const name = `game-${d.getFullYear()}${p(d.getMonth() + 1)}${p(d.getDate())}-${p(d.getHours())}${p(d.getMinutes())}${p(d.getSeconds())}-r${r.round + 1}`;
  const s: SessionReplay = { ...r, name };
  sessionReplays.set([s, ...sessionReplays.get()].slice(0, 50));
  // the server keeps human games too, when it is there
  if (server.get()) {
    api
      .saveReplay(name, r.bytes)
      .then((saved) => sessionReplays.set(sessionReplays.get().map((x) => (x.name === name ? { ...x, savedAs: saved.name } : x))))
      .catch(() => {});
  }
  return s;
}
export const useSessionReplays = () => use(sessionReplays);

/** What the replay page should open next (set by other pages before navigating). */
export const pendingReplay = observable<{ title: string; bytes: Uint8Array } | null>(null);

// ---- routing --------------------------------------------------------------------------------
export type Route = 'play' | 'replay' | 'league' | 'training';
const ROUTES: Route[] = ['play', 'replay', 'league', 'training'];
const fromHash = (): Route => {
  const h = location.hash.slice(1).split('/')[0] as Route;
  return ROUTES.includes(h) ? h : 'play';
};
export function useRoute(): Route {
  const [r, setR] = useState<Route>(fromHash);
  useEffect(() => {
    const f = () => setR(fromHash());
    addEventListener('hashchange', f);
    return () => removeEventListener('hashchange', f);
  }, []);
  return r;
}
export function go(r: Route): void {
  location.hash = r;
}

/** Saves bytes as a file through a temporary link (works where the page may download). */
export function download(name: string, bytes: Uint8Array, type = 'application/octet-stream'): void {
  const url = URL.createObjectURL(new Blob([bytes], { type }));
  const a = document.createElement('a');
  a.href = url;
  a.download = name;
  document.body.append(a);
  a.click();
  a.remove();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

/** A match the play page should set up next (the training page's "watch two checkpoints"). */
export const pendingPlay = observable<{ mode: 'duel' | 'ffa' | 'teams' | 'dm4'; seats: string[]; weapons?: boolean } | null>(null);
