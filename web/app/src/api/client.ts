// The local server's API (crates/arena-server). The app works without it for play and
// replays; the league and the training monitor need it.

export interface ServerInfo {
  name: string;
  version: string;
  kernel: number;
  rules: string;
  api: number;
  dataDir: string;
  runsRoots: string[];
  /** Which bot runtimes the server's machine has (JavaScript needs Node.js, Python needs Python 3). */
  runtimes?: Record<'js' | 'python', { ok: boolean; version: string; reason: string }>;
  /** The package manifest when the server runs from an installed package. */
  package?: { version: string; commit: string; target: string } | null;
}

export interface BotInfo {
  id: string;
  runtime: 'builtin' | 'wasm' | 'js' | 'python' | 'policy';
  version: string;
  /** builtin | sdk | upload | model | run */
  source: string;
  path: string;
  sha256: string;
  size: number;
  added: string;
  note?: string;
  /** False when the server's machine lacks the bot's runtime; `reason` says what is missing. */
  available?: boolean;
  reason?: string;
}

export interface SeasonSummary {
  id: string;
  name: string;
  status: 'queued' | 'running' | 'done' | 'failed';
  created: string;
  games: number;
  done: number;
  bots: string[];
  seconds?: number;
  error?: string;
  kind?: string;
}

export interface Elo {
  rating: number;
  /** Half-width of the 95% interval. */
  ci95: number;
  games: number;
}

export interface Tally {
  games: number;
  wins: number;
  draws: number;
  losses: number;
  win_rate: number;
  win_ci95: [number, number];
}

export interface BotSummary {
  id: string;
  runtime: string;
  games: number;
  duel: Tally;
  ffa_results: Tally;
  elo: Elo | null;
  ffa: { mu: number; sigma: number; games: number } | null;
  ffa_ordinal: number | null;
  faults: number;
  survival_s: number;
  shots_per_game: number;
  hit_rate: number;
  bounce_kill_share: number;
  suicide_rate: number;
  compute_us_mean: number | null;
  compute_us_max: number | null;
  wall_us_mean: number;
  wall_us_max: number;
  skip_rate: number;
}

/** The league report (crates/arena-league, report.rs). */
export interface Ratings {
  season: string;
  games: number;
  seconds: number;
  threads: number;
  decisions: number;
  bots: BotSummary[];
  /** head_to_head[a][b]: the duel score of a against b (win 1, draw 0.5), and games. */
  head_to_head: [number, number][][];
}

export interface SeasonDetail extends SeasonSummary {
  config: unknown;
  ratings: Ratings | null;
}

export interface GameRecord {
  index: number;
  mode: string;
  players: number;
  symmetric: boolean;
  weapons?: boolean;
  seed: number;
  /** Bot index per seat, into the season's bot list. */
  entrants: number[];
  sides: number[];
  outcome: number;
  faults: [number, string][];
  ranks: number[];
  ticks: number;
  play_ticks: number;
}

export interface RunInfo {
  name: string;
  root: string;
  updated: number;
  records: number;
  last: Record<string, unknown> | null;
  checkpoints: string[];
  config?: Record<string, unknown>;
}

export interface Checkpoint {
  file: string;
  bot: string;
  meta: Record<string, unknown> | null;
  size: number;
  updated: number;
}

export interface SavedReplay {
  name: string;
  size: number;
  saved: number;
}

const BASE = '/api';

async function call<T>(path: string, init?: RequestInit): Promise<T> {
  const r = await fetch(BASE + path, init);
  if (!r.ok) {
    let msg = `HTTP ${r.status}`;
    try {
      const j = await r.json();
      if (j.error) msg = j.error;
    } catch {
      /* not JSON */
    }
    throw new Error(msg);
  }
  const type = r.headers.get('content-type') || '';
  return (type.includes('json') ? r.json() : r.arrayBuffer()) as Promise<T>;
}

const json = (body: unknown): RequestInit => ({
  method: 'POST',
  headers: { 'content-type': 'application/json' },
  body: JSON.stringify(body),
});

export const api = {
  info: (signal?: AbortSignal) => call<ServerInfo>('/info', { signal }),
  bots: () => call<BotInfo[]>('/bots'),
  addBot: (id: string, runtime: string, filename: string, bytes: ArrayBuffer) =>
    call<BotInfo>(`/bots?id=${encodeURIComponent(id)}&runtime=${encodeURIComponent(runtime)}&filename=${encodeURIComponent(filename)}`, {
      method: 'POST',
      headers: { 'content-type': 'application/octet-stream' },
      body: bytes,
    }),
  deleteBot: (id: string) => call<{ ok: boolean }>(`/bots/${encodeURIComponent(id)}`, { method: 'DELETE' }),
  botFile: (id: string) => call<ArrayBuffer>(`/bots/${encodeURIComponent(id)}/file`),
  seasons: () => call<SeasonSummary[]>('/seasons'),
  createSeason: (body: {
    name: string;
    bots: string[];
    duel?: { games: number; symmetric: boolean; weapons?: boolean };
    ffa?: { games: number; weapons?: boolean };
    budget_us?: { decide: number; start: number };
    seed?: number;
    kind?: string;
  }) => call<SeasonSummary>('/seasons', json(body)),
  season: (id: string) => call<SeasonDetail>(`/seasons/${encodeURIComponent(id)}`),
  games: (id: string, offset = 0, limit = 100) =>
    call<{ total: number; games: GameRecord[] }>(`/seasons/${encodeURIComponent(id)}/games?offset=${offset}&limit=${limit}`),
  seasonReplay: (id: string, index: number) => call<ArrayBuffer>(`/seasons/${encodeURIComponent(id)}/replays/${index}`),
  replays: () => call<SavedReplay[]>('/replays'),
  saveReplay: (name: string, bytes: Uint8Array) =>
    call<SavedReplay>(`/replays?name=${encodeURIComponent(name)}`, {
      method: 'POST',
      headers: { 'content-type': 'application/octet-stream' },
      body: bytes,
    }),
  replay: (name: string) => call<ArrayBuffer>(`/replays/${encodeURIComponent(name)}`),
  runs: () => call<RunInfo[]>('/runs'),
  runLog: (name: string, from = 0) => call<{ records: Record<string, unknown>[]; next: number }>(`/runs/${encodeURIComponent(name)}/log?from=${from}`),
  checkpoints: (name: string) => call<Checkpoint[]>(`/runs/${encodeURIComponent(name)}/checkpoints`),
};

/** WebSocket URL of a server endpoint, relative to the page's origin. */
export function wsUrl(path: string): string {
  const u = new URL(BASE + path, location.href);
  u.protocol = u.protocol === 'https:' ? 'wss:' : 'ws:';
  return u.toString();
}

export type LiveMessage =
  | { type: 'season'; id: string; status: SeasonSummary['status']; done: number; games: number; error?: string }
  | { type: 'log'; run: string; records: Record<string, unknown>[]; next: number }
  | { type: 'bots' };

/** The server's push channel; reconnects while the page is open. */
export class Live {
  private ws: WebSocket | null = null;
  private subs = new Set<string>();
  private handlers = new Set<(m: LiveMessage) => void>();
  private closed = false;

  constructor() {
    this.open();
  }

  private open() {
    if (this.closed) return;
    const ws = new WebSocket(wsUrl('/live'));
    this.ws = ws;
    ws.onopen = () => {
      for (const s of this.subs) ws.send(JSON.stringify({ subscribe: s }));
    };
    ws.onmessage = (m) => {
      const msg = JSON.parse(m.data as string) as LiveMessage;
      for (const h of this.handlers) h(msg);
    };
    ws.onclose = () => {
      this.ws = null;
      setTimeout(() => this.open(), 2000);
    };
  }

  /** Subscribes to a training run's log (`run:<name>`). Seasons are always pushed. */
  subscribe(topic: string): void {
    this.subs.add(topic);
    if (this.ws?.readyState === WebSocket.OPEN) this.ws.send(JSON.stringify({ subscribe: topic }));
  }

  unsubscribe(topic: string): void {
    this.subs.delete(topic);
    if (this.ws?.readyState === WebSocket.OPEN) this.ws.send(JSON.stringify({ unsubscribe: topic }));
  }

  on(h: (m: LiveMessage) => void): () => void {
    this.handlers.add(h);
    return () => this.handlers.delete(h);
  }

  close(): void {
    this.closed = true;
    this.ws?.close();
  }
}
