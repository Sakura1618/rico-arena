// 观战与回放: any replay (a round just played, a league game, a file) on a timeline that can
// be dragged anywhere, with bullet paths, hit labels and a bot debug layer over the board.
import { useEffect, useRef, useState } from 'react';
import { api, type SavedReplay } from '../api/client';
import { sfx } from '../audio/sfx';
import { BannerView, useRenderer } from '../components/stage';
import { drawOverlay } from '../render/overlay';
import { ReplayPlayer } from '../kernel/replay';
import { sampleReplay } from '../kernel/sample';
import { pendingReplay, useServer, useSessionReplays, useTheme } from '../state';

const SPEEDS = [0.25, 0.5, 1, 2, 4, 8];
const MODE = ['1v1', '四人混战', '团队赛', '死斗'];

export function ReplayPage() {
  const theme = useTheme();
  const info = useServer();
  const session = useSessionReplays();
  const canvas = useRef<HTMLCanvasElement>(null);
  const overlay = useRef<HTMLCanvasElement>(null);
  const renderer = useRenderer(canvas, theme, () => 0);
  const player = useRef<ReplayPlayer | null>(null);
  const playing = useRef(false);
  const speed = useRef(1);
  const acc = useRef(0);
  const opts = useRef({ paths: true, hits: true, debug: false });
  const [, force] = useState(0);
  const rerender = () => force((n) => n + 1);
  const [title, setTitle] = useState<string>('');
  const [error, setError] = useState<string | null>(null);
  const [verdict, setVerdict] = useState<string | null>(null);
  const [saved, setSaved] = useState<SavedReplay[]>([]);
  const seekStats = useRef({ last: 0, max: 0, n: 0 });
  const tickLabel = useRef<HTMLSpanElement>(null);
  const loads = useRef(0);
  const debugAt = useRef<{ tick: number; load: number; inputs: ReturnType<ReplayPlayer['inputs']>; sight: [number, number][]; aims: ReturnType<ReplayPlayer['aims']> } | null>(null);
  const head = useRef<HTMLDivElement>(null);

  // one kernel for replays, then whatever the other pages asked us to open
  useEffect(() => {
    let raf = 0;
    let last = performance.now();
    let stopped = false;
    void ReplayPlayer.create().then((p) => {
      if (stopped) return;
      player.current = p;
      (window as unknown as { __replay: unknown }).__replay = { player: p, seek, open, stats: seekStats.current };
      const want = pendingReplay.get();
      if (want) {
        pendingReplay.set(null);
        open(want.title, want.bytes);
      }
      const loop = (now: number) => {
        const dt = Math.min(100, now - last);
        last = now;
        const pl = player.current;
        if (pl?.meta) {
          let events: ReturnType<ReplayPlayer['advance']> = [];
          if (playing.current) {
            acc.current += (dt * speed.current * 60) / 1000;
            while (acc.current >= 1 && pl.tick < pl.end) {
              events = events.concat(pl.advance());
              acc.current -= 1;
            }
            if (pl.tick >= pl.end) {
              playing.current = false;
              acc.current = 0;
              rerender();
            }
          }
          for (const e of events) {
            renderer.current?.event(e);
            sfx.event(e);
          }
          paint(playing.current ? Math.min(1, acc.current) : 1, now);
        }
        raf = requestAnimationFrame(loop);
      };
      raf = requestAnimationFrame(loop);
    });
    return () => {
      stopped = true;
      cancelAnimationFrame(raf);
    };
  }, []);

  useEffect(() => {
    if (info) api.replays().then(setSaved).catch(() => setSaved([]));
  }, [info, session.length]);

  function paint(alpha: number, now = performance.now()) {
    const pl = player.current;
    const r = renderer.current;
    if (!pl?.meta || !r || !overlay.current) return;
    const view = pl.view(alpha, now, !playing.current);
    r.frame(view);
    const o = opts.current;
    // the debug layer simulates every seat's shot: once per tick, not once per frame
    let dbg = debugAt.current;
    if (o.debug && (!dbg || dbg.tick !== pl.tick || dbg.load !== loads.current)) {
      dbg = { tick: pl.tick, load: loads.current, inputs: pl.inputs(), sight: pl.sight(), aims: pl.aims() };
      debugAt.current = dbg;
    }
    drawOverlay(overlay.current, {
      view,
      layout: r.layout(),
      tick: pl.tick,
      paths: o.paths ? pl.paths : undefined,
      hits: o.hits ? pl.hits : undefined,
      inputs: o.debug ? dbg!.inputs : undefined,
      sight: o.debug ? dbg!.sight : undefined,
      aims: o.debug ? dbg!.aims : undefined,
    });
    if (tickLabel.current) tickLabel.current.textContent = `${pl.tick} / ${pl.end} tick · ${(pl.tick / 60).toFixed(2)} s`;
    if (head.current) head.current.style.left = `${(pl.tick / Math.max(1, pl.end)) * 100}%`;
  }

  function seek(tick: number) {
    const pl = player.current;
    if (!pl?.meta) return;
    const t0 = performance.now();
    acc.current = 0;
    for (const e of pl.seek(tick)) renderer.current?.event(e);
    paint(1);
    const ms = performance.now() - t0;
    const s = seekStats.current;
    s.last = ms;
    s.max = Math.max(s.max, ms);
    s.n += 1;
  }

  function open(name: string, bytes: Uint8Array) {
    const pl = player.current;
    if (!pl) return;
    try {
      pl.load(bytes);
      loads.current += 1;
      setTitle(name);
      setError(null);
      setVerdict(null);
      playing.current = false;
      acc.current = 0;
      seekStats.current.max = 0;
      seekStats.current.n = 0;
      renderer.current?.event({ type: 'roundStart', round: 0 });
      paint(1);
      rerender();
    } catch (err) {
      setError(`打不开这个回放：${err instanceof Error ? err.message : err}`);
    }
  }

  async function openFile(f: File) {
    open(f.name, new Uint8Array(await f.arrayBuffer()));
  }

  // keyboard: space plays, arrows step, shift-arrows a second
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const pl = player.current;
      if (!pl?.meta || e.target instanceof HTMLInputElement || e.target instanceof HTMLSelectElement) return;
      if (e.code === 'Space') {
        e.preventDefault();
        toggle();
      } else if (e.code === 'ArrowRight' || e.code === 'ArrowLeft') {
        e.preventDefault();
        playing.current = false;
        seek(pl.tick + (e.code === 'ArrowRight' ? 1 : -1) * (e.shiftKey ? 60 : 1));
        rerender();
      } else if (e.code === 'Home') seek(0);
      else if (e.code === 'End') seek(pl.end);
    };
    addEventListener('keydown', onKey);
    return () => removeEventListener('keydown', onKey);
  });

  function toggle() {
    const pl = player.current;
    if (!pl?.meta) return;
    if (!playing.current && pl.tick >= pl.end) seek(0);
    playing.current = !playing.current;
    rerender();
  }

  const track = useRef<HTMLDivElement>(null);
  function scrub(e: React.PointerEvent) {
    const pl = player.current;
    if (!pl?.meta || !track.current) return;
    const r = track.current.getBoundingClientRect();
    seek(((e.clientX - r.left) / r.width) * pl.end);
  }

  const pl = player.current;
  const meta = pl?.meta;
  const o = opts.current;
  const setOpt = (k: keyof typeof o) => (e: React.ChangeEvent<HTMLInputElement>) => {
    o[k] = e.target.checked;
    paint(1);
    rerender();
  };

  return (
    <div className="page split" data-page="replay">
      <div className="stage-wrap">
        <div className="stage">
          <canvas ref={canvas} data-testid="board" />
          <canvas ref={overlay} className="overlay" data-testid="overlay" />
          {pl && meta && <BannerView banner={pl.view(1, 0, false).banner} paused={false} round={0} />}
          {!meta && (
            <div className="banner">
              <div className="result" style={{ pointerEvents: 'auto' }}>
                <small>回放</small>
                <strong>打开一局回放</strong>
              </div>
            </div>
          )}
        </div>
        <div className="timeline">
          <div className="track" ref={track} data-testid="timeline" onPointerDown={(e) => { (e.target as HTMLElement).setPointerCapture(e.pointerId); playing.current = false; scrub(e); }} onPointerMove={(e) => e.buttons && scrub(e)}>
            {meta &&
              pl!.marks.map((m, i) => (
                <span key={i} className={`marker ${m.kind}`} style={{ left: `${(m.tick / Math.max(1, meta.end)) * 100}%`, ['--c' as string]: `var(--seat-${m.seat + 1})` }} title={m.kind === 'kill' ? `${m.seat + 1} 号被击毁 · ${(m.tick / 60).toFixed(1)} s` : undefined} />
              ))}
            <div className="head" ref={head} />
          </div>
          <div className="transport">
            <button className="primary" onClick={toggle} disabled={!meta} id="play-toggle">
              {playing.current ? '暂停' : '播放'}
            </button>
            <button onClick={() => pl && seek(pl.tick - 1)} disabled={!meta} aria-label="后退一个 tick">−1</button>
            <button onClick={() => pl && seek(pl.tick + 1)} disabled={!meta} aria-label="前进一个 tick">+1</button>
            <label className="inline">
              速度
              <select defaultValue="1" onChange={(e) => (speed.current = Number(e.target.value))}>
                {SPEEDS.map((s) => (
                  <option key={s} value={s}>
                    {s}×
                  </option>
                ))}
              </select>
            </label>
            <span className="mono small muted" ref={tickLabel} />
            <span className="mono small muted" data-testid="seek-ms">
              {seekStats.current.n > 0 && `拖动响应 ${seekStats.current.last.toFixed(1)} ms（最慢 ${seekStats.current.max.toFixed(1)} ms）`}
            </span>
          </div>
        </div>
      </div>
      <aside>
        <section className="panel">
          <h2>打开</h2>
          <div className="stack" style={{ gap: 8 }}>
            <label className="field">
              回放文件（.rep）
              <input type="file" accept=".rep,application/octet-stream" onChange={(e) => e.target.files?.[0] && openFile(e.target.files[0])} />
            </label>
            <div className="row">
              <button
                id="sample"
                onClick={async () => {
                  const s = await sampleReplay('dm4');
                  open(`示例：内置 bot 四人死斗（${s.ticks} tick，模拟用时 ${s.ms.toFixed(0)} ms）`, s.bytes);
                }}
              >
                示例回放
              </button>
              <span className="muted small">内置 bot 四人死斗，在本页现场模拟</span>
            </div>
            {session.length > 0 && (
              <div className="list">
                {session.slice(0, 6).map((r) => (
                  <div className="item" key={r.name} aria-selected={title === r.name}>
                    <span className="grow small mono">本次 · 第 {r.round + 1} 回合 · {(r.ticks / 60).toFixed(1)} s</span>
                    <button className="ghost" onClick={() => open(r.name, r.bytes)}>打开</button>
                  </div>
                ))}
              </div>
            )}
            {info && saved.length > 0 && (
              <div className="list">
                {saved.slice(0, 8).map((r) => (
                  <div className="item" key={r.name} aria-selected={title === r.name}>
                    <span className="grow small mono" title={r.name}>{r.name}</span>
                    <button className="ghost" onClick={async () => open(r.name, new Uint8Array(await api.replay(r.name)))}>打开</button>
                  </div>
                ))}
              </div>
            )}
            {!info && <p className="muted small" style={{ margin: 0 }}>联赛的回放从联赛页打开（需要本地服务）。</p>}
            {error && <p className="error small" style={{ margin: 0 }}>{error}</p>}
          </div>
        </section>
        {meta && pl && (
          <>
            <section className="panel">
              <h2>这一局</h2>
              <dl className="kv">
                <dt>名称</dt>
                <dd className="mono small">{title}</dd>
                <dt>模式</dt>
                <dd>{MODE[meta.mode]}{meta.symmetric ? '，对称地图' : ''}</dd>
                <dt>长度</dt>
                <dd className="num">{meta.end} tick（{(meta.end / 60).toFixed(1)} s）</dd>
                <dt>结果</dt>
                <dd>{meta.outcome === -2 ? '判负中止' : meta.outcome === -1 ? '平局' : `${meta.outcome + 1} 号获胜`}</dd>
                <dt>种子</dt>
                <dd className="mono small">{meta.seed}</dd>
                <dt>版本</dt>
                <dd className="mono small">内核 {meta.kernel} · 规则 {meta.rules.slice(0, 8)} · 格式 {meta.format}</dd>
              </dl>
              <div className="scores" style={{ marginTop: 10 }}>
                {meta.seats.map((s, i) => {
                  const inp = o.debug ? pl.inputs()[i] : null;
                  return (
                    <div className="seat-row" key={i} style={{ ['--c' as string]: `var(--seat-${i + 1})` }}>
                      <span className="seat-badge">{i + 1}</span>
                      <span className="name mono small" title={s}>{s}</span>
                      <span className="mono small muted">{inp ? `${inp.mv} / ${inp.turn}${inp.fire ? ' ●' : ''}` : (meta.forfeit >> i) & 1 ? '判负' : ''}</span>
                    </div>
                  );
                })}
              </div>
            </section>
            <section className="panel">
              <h2>叠加显示</h2>
              <div className="stack" style={{ gap: 6 }}>
                <label className="inline"><input type="checkbox" checked={o.paths} onChange={setOpt('paths')} /> 弹道（实线已飞，虚线将飞）</label>
                <label className="inline"><input type="checkbox" checked={o.hits} onChange={setOpt('hits')} /> 击毁标注</label>
                <label className="inline"><input type="checkbox" checked={o.debug} onChange={setOpt('debug')} data-testid="debug-toggle" /> bot 调试：输入、视线、开火预判</label>
              </div>
            </section>
            <section className="panel">
              <h2>校验</h2>
              <div className="row">
                <button
                  onClick={() => {
                    const t0 = performance.now();
                    const err = pl.verify();
                    setVerdict(err ? `不一致：${err}` : `通过：重算 ${meta.end} tick，全部哈希一致（${(performance.now() - t0).toFixed(1)} ms）`);
                  }}
                  data-testid="verify"
                >
                  重算校验
                </button>
              </div>
              {verdict && <p className={`small ${verdict.startsWith('通过') ? '' : 'error'}`} data-testid="verdict" style={{ marginBottom: 0 }}>{verdict}</p>}
            </section>
          </>
        )}
      </aside>
    </div>
  );
}
