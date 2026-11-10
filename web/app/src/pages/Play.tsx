// 真人对战: humans against the built-in bot, a trained policy or a bot on the local server;
// two players on one keyboard (or two gamepads). Every round becomes a replay.
import { useEffect, useMemo, useRef, useState } from 'react';
import { api, type BotInfo } from '../api/client';
import { sfx } from '../audio/sfx';
import { armsText, BannerView, hudKey, useRenderer } from '../components/stage';
import policyUrl from '../generated/duel-m6.policy?url';
import { loadBytes } from '../kernel/bytes';
import { Game, MODES, seatName, type ModeName, type SeatSpec } from '../kernel/game';
import { scores, type View } from '../kernel/geometry';
import { gamepads, installKeyboard, touchOnly, virtualPad } from '../kernel/input';
import { wsUrl } from '../api/client';
import { addSessionReplay, download, go, pendingPlay, pendingReplay, recalled, STANDALONE, remember, useServer, useSessionReplays, useTheme } from '../state';

/** A seat choice in the menu: an id that maps to a SeatSpec. */
interface Choice {
  id: string;
  label: string;
  group: string;
}

const BUILTIN_CHOICES: Choice[] = [
  { id: 'p1', label: '玩家 1（WASD 空格 / 手柄 1）', group: '真人' },
  { id: 'p2', label: '玩家 2（方向键 回车 / 手柄 2）', group: '真人' },
  { id: 'builtin', label: '内置 bot', group: '电脑' },
  { id: 'policy:duel-m6', label: '强化学习策略 duel-m6', group: '电脑' },
  { id: 'idle', label: '不动', group: '电脑' },
];

let bundledPolicy: Promise<Uint8Array> | null = null;
const loadBundledPolicy = () =>
  (bundledPolicy ??= loadBytes(policyUrl));

async function toSpec(id: string, bots: BotInfo[]): Promise<SeatSpec> {
  if (id === 'p1' || id === 'p2') return { kind: 'human', who: id };
  if (id === 'builtin') return { kind: 'builtin' };
  if (id === 'idle') return { kind: 'idle' };
  if (id === 'policy:duel-m6') return { kind: 'policy', name: 'duel-m6', bytes: await loadBundledPolicy() };
  if (id.startsWith('server:')) {
    const bot = id.slice(7);
    const list = bots.length ? bots : await api.bots().catch(() => [] as BotInfo[]);
    const info = list.find((b) => b.id === bot);
    // a remembered seat whose runtime this machine lacks plays as the built-in bot
    if (info?.available === false) return { kind: 'builtin' };
    // trained policies run in the page, like the built-in bot; other bots on the server
    if (info?.runtime === 'policy') return { kind: 'policy', name: bot, bytes: new Uint8Array(await api.botFile(bot)) };
    return { kind: 'server', bot };
  }
  return { kind: 'builtin' };
}

const defaultSeats = (mode: ModeName): string[] => {
  const n = MODES[mode].players;
  const touch = touchOnly();
  return Array.from({ length: n }, (_, i) => (i === 0 && !touch ? 'p1' : 'builtin'));
};

export function Play() {
  const theme = useTheme();
  const info = useServer();
  const replays = useSessionReplays();
  const canvas = useRef<HTMLCanvasElement>(null);
  const game = useRef<Game | null>(null);
  const roundRef = useRef(0);
  const renderer = useRenderer(canvas, theme, () => roundRef.current);
  // another page may have set up the match (the training page's checkpoint match)
  const [handed] = useState(() => {
    const p = pendingPlay.get();
    pendingPlay.set(null);
    return p;
  });
  const [mode, setMode] = useState<ModeName>(handed?.mode ?? ((recalled.mode as ModeName) in MODES ? (recalled.mode as ModeName) : 'duel'));
  const [seats, setSeats] = useState<string[]>(() => {
    if (handed) return handed.seats;
    // the bundled policy was duel-m3 before M6
    const saved = (recalled.seats as string[] | undefined)?.map((s) => (s === 'policy:duel-m3' ? 'policy:duel-m6' : s));
    return saved && saved.length === MODES[mode].players ? saved : defaultSeats(mode);
  });
  const [weapons, setWeapons] = useState<boolean>(handed?.weapons ?? (recalled.weapons as boolean | undefined) ?? true);
  const [bots, setBots] = useState<BotInfo[]>([]);
  const [hud, setHud] = useState<{ view: View | null; key: string }>({ view: null, key: '' });
  const [paused, setPaused] = useState(false);
  const [muted, setMuted] = useState(sfx.muted);
  const [notice, setNotice] = useState<string | null>(null);
  const [pads, setPads] = useState(0);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (info) api.bots().then(setBots).catch(() => setBots([]));
    else setBots([]);
  }, [info]);

  const choices = useMemo(() => {
    const server = bots.filter((b) => b.runtime !== 'builtin' && b.available !== false).map((b) => ({ id: `server:${b.id}`, label: `${b.id}（${b.runtime}）`, group: '本地服务' }));
    return [...BUILTIN_CHOICES, ...server];
  }, [bots]);

  // the game: started once, then reconfigured by restart()
  useEffect(() => {
    installKeyboard();
    let stopped = false;
    let lastKey = '';
    (async () => {
      try {
        const specs = await Promise.all(seats.map((s) => toSpec(s, bots)));
        if (stopped) return;
        const g = await Game.start({
          mode,
          seats: specs,
          weapons,
          // the server may be found after the page opened: always try it when served over HTTP
          botUrl: location.protocol.startsWith('http') && !STANDALONE ? wsUrl('/bot') : undefined,
          onFrame: (view) => {
            roundRef.current = view.match.round;
            renderer.current?.frame(view);
            sfx.theme = document.documentElement.dataset.theme as never;
            sfx.countdown(view.banner?.kind === 'countdown' ? view.banner.seconds : null);
            const k = hudKey(view, scores(view));
            if (k !== lastKey) {
              lastKey = k;
              setHud({ view, key: k });
            }
          },
          onEvent: (e) => {
            renderer.current?.event(e);
            const L = renderer.current?.layout();
            const pan = 'x' in e && L && L.W ? Math.max(-1, Math.min(1, ((L.ox + e.x * L.S) / L.W) * 2 - 1)) : 0;
            sfx.event(e, pan);
          },
          onReplay: (r) => addSessionReplay(r),
          onNotice: (t) => setNotice(t),
        });
        if (stopped) g.stop();
        else {
          game.current = g;
          (window as unknown as { __game: Game }).__game = g; // for the end-to-end tests
        }
      } catch (err) {
        setError(String(err instanceof Error ? err.message : err));
      }
    })();
    const padTimer = setInterval(() => setPads(gamepads()), 1000);
    return () => {
      stopped = true;
      clearInterval(padTimer);
      game.current?.stop();
      game.current = null;
    };
    // the match restarts through restart(); the effect runs once per mount
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.code === 'KeyP' && !e.repeat && game.current) setPaused(game.current.pause());
    };
    addEventListener('keydown', onKey);
    return () => removeEventListener('keydown', onKey);
  }, []);

  async function restart(m = mode, s = seats, w = weapons) {
    setNotice(null);
    setError(null);
    remember({ mode: m, seats: s, weapons: w });
    try {
      const specs = await Promise.all(s.map((x) => toSpec(x, bots)));
      game.current?.restart(m, specs, w);
      setPaused(false);
      game.current?.pause(false);
    } catch (err) {
      setError(String(err instanceof Error ? err.message : err));
    }
  }

  function changeMode(m: ModeName) {
    const n = MODES[m].players;
    const s = Array.from({ length: n }, (_, i) => seats[i] ?? 'builtin');
    setMode(m);
    setSeats(s);
    void restart(m, s);
  }

  function changeSeat(i: number, id: string) {
    const s = seats.map((x, k) => (k === i ? id : x));
    setSeats(s);
    void restart(mode, s);
  }

  const view = hud.view;
  const sc = view ? scores(view) : [];
  const touch = touchOnly();
  const humans = seats.filter((s) => s === 'p1' || s === 'p2').length;

  return (
    <div className="page split" data-page="play">
      <div className="stage-wrap">
        <div className="stage">
          <canvas ref={canvas} data-testid="board" />
          {view && <BannerView banner={view.banner} paused={view.paused} round={view.match.round} />}
        </div>
        {touch && seats.includes('p1') && <TouchPad />}
      </div>
      <aside>
        <section className="panel" aria-label="比分">
          <h2>比分 · 第 {view ? view.match.round + 1 : 1} 回合</h2>
          <div className="scores" data-testid="scores">
            {view?.match.names.map((name, i) => (
              <div className="seat-row" key={i} style={{ ['--c' as string]: `var(--seat-${i + 1})` }}>
                <span className="seat-badge">{i + 1}</span>
                <span className="name" title={name}>
                  {name}
                  {armsText(view.cur.tanks[i]) && <small className="arms" data-testid={`arms-${i}`}>{armsText(view.cur.tanks[i])}</small>}
                </span>
                <span className="score num">{sc[i]}</span>
              </div>
            ))}
          </div>
        </section>
        <section className="panel" aria-label="对局设置">
          <h2>对局</h2>
          <div className="stack" style={{ gap: 8 }}>
            <label className="field">
              模式
              <select id="mode" value={mode} onChange={(e) => changeMode(e.target.value as ModeName)}>
                {(Object.keys(MODES) as ModeName[]).map((m) => (
                  <option key={m} value={m}>
                    {MODES[m].label}
                  </option>
                ))}
              </select>
            </label>
            {seats.map((s, i) => (
              <label className="field" key={i}>
                {i + 1} 号座位
                <select data-seat={i} value={s} onChange={(e) => changeSeat(i, e.target.value)}>
                  {['真人', '电脑', '本地服务'].map((g) => {
                    const items = choices.filter((c) => c.group === g);
                    return items.length ? (
                      <optgroup key={g} label={g}>
                        {items.map((c) => (
                          <option key={c.id} value={c.id}>
                            {c.label}
                          </option>
                        ))}
                      </optgroup>
                    ) : null;
                  })}
                </select>
              </label>
            ))}
            <label className="check">
              <input
                type="checkbox"
                id="weapons"
                checked={weapons}
                onChange={(e) => {
                  setWeapons(e.target.checked);
                  void restart(mode, seats, e.target.checked);
                }}
              />
              道具箱与武器
            </label>
            <div className="row">
              <button className="primary" id="restart" onClick={() => restart()}>新对局</button>
              <button id="pause" aria-pressed={paused} onClick={() => game.current && setPaused(game.current.pause())}>
                {paused ? '继续' : '暂停'}
              </button>
              <button
                className="ghost"
                aria-pressed={muted}
                onClick={() => {
                  sfx.setMuted(!muted);
                  setMuted(!muted);
                }}
              >
                {muted ? '已静音' : '音效开'}
              </button>
            </div>
            <p className="muted small" style={{ margin: 0 }}>
              {humans === 0 ? '电脑对战，按 P 暂停。' : '1P：WASD 移动，空格开火；2P：方向键，回车开火。P 暂停，T 换主题。'}
              {pads > 0 && ` 已连接 ${pads} 个手柄。`}
            </p>
            {notice && <p className="small error" style={{ margin: 0 }}>{notice}</p>}
            {error && <p className="small error" style={{ margin: 0 }}>{error}</p>}
          </div>
        </section>
        <section className="panel" aria-label="本次回放">
          <h2>本次对局的回放</h2>
          {replays.length === 0 ? (
            <p className="muted small" style={{ margin: 0 }}>每打完一回合，这里多一条回放。</p>
          ) : (
            <div className="list" data-testid="session-replays">
              {replays.slice(0, 8).map((r) => (
                <div className="item" key={r.name}>
                  <span className="grow small mono" title={r.labels.join(' vs ')}>
                    第 {r.round + 1} 回合 · {r.winner >= 0 ? `${r.winner + 1} 号胜` : '平'} · {(r.ticks / 60).toFixed(1)} s
                  </span>
                  <button
                    className="ghost"
                    onClick={() => {
                      pendingReplay.set({ title: r.name, bytes: r.bytes });
                      go('replay');
                    }}
                  >
                    回放
                  </button>
                  {!STANDALONE && <button className="ghost" onClick={() => download(`${r.name}.rep`, r.bytes)}>下载</button>}
                </div>
              ))}
            </div>
          )}
        </section>
      </aside>
    </div>
  );
}

function TouchPad() {
  const hold = (mv: number, turn: number) => ({
    onPointerDown: () => Object.assign(virtualPad.p1, { mv, turn }),
    onPointerUp: () => Object.assign(virtualPad.p1, { mv: 0, turn: 0 }),
    onPointerLeave: () => Object.assign(virtualPad.p1, { mv: 0, turn: 0 }),
  });
  return (
    <div className="touchpad" aria-label="触屏操作">
      <button {...hold(0, -1)} aria-label="左转">⟲</button>
      <button {...hold(1, 0)} aria-label="前进">▲</button>
      <button {...hold(0, 1)} aria-label="右转">⟳</button>
      <button {...hold(-1, 0)} aria-label="后退">▼</button>
      <button
        className="primary"
        onPointerDown={() => Object.assign(virtualPad.p1, { fire: true, holding: true })}
        onPointerUp={() => (virtualPad.p1.holding = false)}
        onPointerLeave={() => (virtualPad.p1.holding = false)}
        aria-label="开火"
      >
        开火
      </button>
    </div>
  );
}

export { seatName };
