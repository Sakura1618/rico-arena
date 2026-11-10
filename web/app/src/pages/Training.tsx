// 训练监控: training runs found by the local server (the trainer's log.jsonl), refreshed
// live; throughput, losses, strength over time; checkpoints, and matches between them.
import { useEffect, useMemo, useRef, useState } from 'react';
import { api, type BotInfo, type Checkpoint, type RunInfo, type SeasonDetail, type SeasonSummary } from '../api/client';
import { Chart } from '../components/Chart';
import { go, liveChannel, pendingPlay, useServer } from '../state';
import { NeedServer } from './League';

type Rec = Record<string, unknown>;
const num = (v: unknown): number | null => (typeof v === 'number' && Number.isFinite(v) ? v : null);
const pair = (v: unknown): number | null => (Array.isArray(v) && typeof v[0] === 'number' ? v[0] : null);
const ago = (ms: number) => {
  const s = Math.max(0, (Date.now() - ms) / 1000);
  return s < 90 ? `${s.toFixed(0)} 秒前` : s < 5400 ? `${(s / 60).toFixed(0)} 分钟前` : s < 172800 ? `${(s / 3600).toFixed(0)} 小时前` : `${(s / 86400).toFixed(0)} 天前`;
};

export function Training() {
  const info = useServer();
  const [runs, setRuns] = useState<RunInfo[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  useEffect(() => {
    if (!info) return;
    const load = () =>
      api.runs().then((r) => {
        setRuns(r);
        setSelected((cur) => cur ?? r[0]?.name ?? null);
      });
    void load();
    const t = setInterval(load, 15000);
    return () => clearInterval(t);
  }, [info]);
  if (!info) return <NeedServer what="训练监控" />;
  return (
    <div className="page stack" data-page="training">
      <section className="panel" aria-label="训练列表">
        <h2>训练</h2>
        {runs.length === 0 ? (
          <p className="muted small" style={{ margin: 0, overflowWrap: 'anywhere' }} data-testid="no-runs">
            没找到训练目录。服务端在这些位置找含 <code>log.jsonl</code> 的子目录：{info.runsRoots.map((r) => <code key={r}>{r}</code>)}；也可以用 <code>--runs 目录</code> 指定。
          </p>
        ) : (
          <div className="list" data-testid="runs">
            {runs.map((r) => {
              const last = (r.last ?? {}) as Rec;
              const ev = last.eval_bot as Rec | undefined;
              return (
                <button key={r.name} className="item ghost" aria-selected={r.name === selected} onClick={() => setSelected(r.name)} style={{ width: '100%', textAlign: 'left' }}>
                  <span className="grow">
                    <span className="mono">{r.name}</span>
                    <span className="muted small"> · {r.records} 轮 · 更新于 {ago(r.updated)}</span>
                  </span>
                  <span className="small num muted">
                    {num(last.sps) !== null && `${((last.sps as number) / 1e6).toFixed(2)} M 步/秒`}
                    {ev && num(ev.win) !== null && ` · 对内置 bot ${((ev.win as number) * 100).toFixed(1)}%`}
                  </span>
                </button>
              );
            })}
          </div>
        )}
      </section>
      {selected && <Run key={selected} run={runs.find((r) => r.name === selected)!} />}
      <CheckpointMatch />
    </div>
  );
}

function Run({ run }: { run: RunInfo }) {
  const [records, setRecords] = useState<Rec[]>([]);
  const next = useRef(0);
  const [checkpoints, setCheckpoints] = useState<Checkpoint[]>([]);
  const [live, setLive] = useState(0);

  useEffect(() => {
    let stop = false;
    // one read of the file at a time; anything that arrives meanwhile asks for another
    let reading = false, again = false;
    const catchUp = async () => {
      if (reading) {
        again = true;
        return;
      }
      reading = true;
      try {
        do {
          again = false;
          const r = await api.runLog(run.name, next.current);
          if (stop) return;
          next.current = r.next;
          if (r.records.length) setRecords((old) => old.concat(r.records));
        } while (again);
      } finally {
        reading = false;
      }
    };
    void catchUp();
    api.checkpoints(run.name).then(setCheckpoints).catch(() => {});
    const ch = liveChannel();
    const topic = `run:${run.name}`;
    ch?.subscribe(topic);
    const off = ch?.on((m) => {
      if (m.type !== 'log' || m.run !== run.name) return;
      const first = m.next - m.records.length;
      // missed lines, or a read in flight that may already hold these: read from the file
      if (first > next.current || reading) void catchUp();
      else {
        const fresh = m.records.slice(next.current - first);
        next.current = m.next;
        if (fresh.length) {
          setRecords((old) => old.concat(fresh));
          setLive((n) => n + fresh.length);
        }
      }
      api.checkpoints(run.name).then(setCheckpoints).catch(() => {});
    });
    return () => {
      stop = true;
      off?.();
      ch?.unsubscribe(topic);
    };
  }, [run.name]);

  const iters = records.filter((r) => num(r.iter) !== null);
  const charts = useMemo(() => {
    const x = iters.map((r) => r.iter as number);
    const col = (f: (r: Rec) => number | null) => iters.map(f);
    return {
      x,
      sps: [x, col((r) => (num(r.sps) !== null ? (r.sps as number) / 1e6 : null))],
      strength: [
        x,
        col((r) => (r.eval_bot ? num((r.eval_bot as Rec).win) : null)),
        col((r) => pair(r.vs_bot)),
        col((r) => pair(r.vs_snapshot)),
      ],
      loss: [x, col((r) => num(r.pg)), col((r) => num(r.vf))],
      ent: [x, col((r) => num(r.ent)), col((r) => num(r.kl))],
    };
  }, [records.length]);
  const last = iters[iters.length - 1] ?? {};
  const recent = iters.slice(-10).map((r) => num(r.sps) ?? 0);
  const avgSps = recent.length ? recent.reduce((a, b) => a + b, 0) / recent.length : 0;
  const evals = iters.filter((r) => r.eval_bot).map((r) => (r.eval_bot as Rec).win as number);
  const args = ((run.config?.args ?? {}) as Rec) || {};

  return (
    <section className="panel" aria-label="训练详情" data-testid="run-detail">
      <h2>
        {run.name}
        {live > 0 && <span className="muted"> · 实时 +{live}</span>}
      </h2>
      <div className="tiles">
        <div className="tile"><span className="k">迭代</span><span className="v" data-testid="iter">{num(last.iter) ?? '—'}</span></div>
        <div className="tile"><span className="k">样本</span><span className="v">{num(last.samples) !== null ? `${((last.samples as number) / 1e6).toFixed(1)} M` : '—'}</span></div>
        <div className="tile"><span className="k">吞吐（近 10 轮）</span><span className="v">{avgSps ? `${(avgSps / 1e6).toFixed(2)} M/s` : '—'}</span></div>
        <div className="tile"><span className="k">已训练</span><span className="v">{num(last.time) !== null ? `${((last.time as number) / 60).toFixed(1)} 分` : '—'}</span></div>
        <div className="tile"><span className="k">学习率</span><span className="v">{num(last.lr) ?? '—'}</span></div>
        <div className="tile"><span className="k">最好评测胜率</span><span className="v">{evals.length ? `${(Math.max(...evals) * 100).toFixed(1)}%` : '—'}</span></div>
        <div className="tile"><span className="k">模式</span><span className="v">{String(args.mode ?? '—')}</span></div>
      </div>
      <p className="muted small mono" style={{ marginTop: 0 }}>{run.root}</p>
      <div className="cols">
        <Chart title="吞吐（百万步/秒）" xLabel="迭代" series={[{ label: '步/秒', color: 'seat-1' }]} data={charts.sps} testId="chart-sps" />
        <Chart
          title="强度演进：对内置 bot 的胜率"
          xLabel="迭代"
          yRange={[0, 1]}
          series={[
            { label: '评测胜率', color: 'accent', points: true },
            { label: '训练中对 bot', color: 'seat-3' },
            { label: '对历史快照', color: 'seat-4' },
          ]}
          data={charts.strength}
          testId="chart-strength"
        />
        <Chart title="损失" xLabel="迭代" series={[{ label: '策略 pg', color: 'seat-2' }, { label: '价值 vf', color: 'seat-3', scale: 'vf' }]} data={charts.loss} />
        <Chart title="熵与 KL" xLabel="迭代" series={[{ label: '熵', color: 'seat-4' }, { label: 'KL', color: 'seat-1', scale: 'kl' }]} data={charts.ent} />
      </div>
      <h2 style={{ marginTop: 14 }}>检查点</h2>
      {checkpoints.length === 0 ? (
        <p className="muted small">这个训练还没有 <code>.policy</code> 检查点（训练保存时会一并写出；旧的 <code>.pt</code> 用 <code>python -m rico_arena.train.export</code> 转换）。</p>
      ) : (
        <div className="list">
          {checkpoints.map((c) => {
            const m = (c.meta ?? {}) as Rec;
            const ev = m.eval as Rec | undefined;
            return (
              <div className="item" key={c.file}>
                <span className="grow">
                  <span className="mono">{c.bot}</span>
                  <span className="muted small">
                    {' '}· 第 {String(m.iteration ?? '?')} 轮{ev && num(ev.win) !== null ? ` · 评测胜率 ${((ev.win as number) * 100).toFixed(1)}%` : ''} · {ago(c.updated)}
                  </span>
                </span>
                <button
                  className="ghost"
                  onClick={() => {
                    pendingPlay.set({ mode: 'duel', seats: [`server:${c.bot}`, 'builtin'] });
                    go('play');
                  }}
                >
                  对内置 bot 观战
                </button>
              </div>
            );
          })}
        </div>
      )}
    </section>
  );
}

/** Two policies (or a policy and a scripted bot) play N games on the server. */
function CheckpointMatch() {
  const [bots, setBots] = useState<BotInfo[]>([]);
  const [a, setA] = useState('');
  const [b, setB] = useState('builtin');
  const [games, setGames] = useState(200);
  const [match, setMatch] = useState<SeasonSummary | null>(null);
  const [detail, setDetail] = useState<SeasonDetail | null>(null);
  const [error, setError] = useState<string | null>(null);
  useEffect(() => {
    api.bots().then((list) => {
      setBots(list);
      setA((cur) => cur || list.find((x) => x.runtime === 'policy')?.id || '');
    });
  }, []);
  useEffect(() => {
    if (!match) return;
    return liveChannel()?.on((m) => {
      if (m.type === 'season' && m.id === match.id) {
        setMatch((s) => (s ? { ...s, status: m.status, done: m.done } : s));
        if (m.status === 'done') api.season(match.id).then(setDetail);
        if (m.status === 'failed') setError(m.error ?? '失败');
      }
    });
  }, [match?.id]);

  async function start() {
    setError(null);
    setDetail(null);
    try {
      const s = await api.createSeason({ name: `${a} 对 ${b}`, kind: 'match', bots: [a, b], duel: { games: 2 * Math.ceil(games / 2), symmetric: true } });
      setMatch(s);
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    }
  }

  const candidates = bots;
  const r = detail?.ratings;
  const score = r?.head_to_head[0]?.[1];
  const tally = r?.bots[0]?.duel;
  return (
    <section className="panel" aria-label="检查点对战">
      <h2>检查点对战</h2>
      <div className="row">
        <select value={a} onChange={(e) => setA(e.target.value)} data-testid="match-a">
          {candidates.map((x) => (
            <option key={x.id} value={x.id}>{x.id}</option>
          ))}
        </select>
        <span>对</span>
        <select value={b} onChange={(e) => setB(e.target.value)} data-testid="match-b">
          {candidates.map((x) => (
            <option key={x.id} value={x.id}>{x.id}</option>
          ))}
        </select>
        <label className="inline">
          局数
          <input type="number" min={2} max={20000} step={2} value={games} onChange={(e) => setGames(Number(e.target.value))} style={{ width: 90 }} />
        </label>
        <button className="primary" disabled={!a || !b || a === b || (match?.status === 'running')} onClick={start} data-testid="match-start">
          开始
        </button>
        <button
          className="ghost"
          disabled={!a || !b}
          onClick={() => {
            pendingPlay.set({ mode: 'duel', seats: [`server:${a}`, b === 'builtin' ? 'builtin' : `server:${b}`] });
            go('play');
          }}
        >
          观看一局
        </button>
      </div>
      <p className="muted small">成对种子、交换座位、对称地图；在本地服务上全速跑，结果也会出现在联赛页。</p>
      {match && match.status !== 'done' && (
        <div className="progress" style={{ maxWidth: 420 }}>
          <span style={{ width: `${(match.done / Math.max(1, match.games)) * 100}%` }} />
        </div>
      )}
      {error && <p className="error small">{error}</p>}
      {score && tally && (
        <p data-testid="match-result">
          <strong className="mono">{a}</strong> 对 <strong className="mono">{b}</strong>：{tally.wins} 胜 {tally.draws} 平 {tally.losses} 负，得分率 {(score[0] * 100).toFixed(1)}%（{detail!.seconds?.toFixed(1)} 秒，{score[1]} 局）
          {r!.bots[0].elo && r!.bots[1].elo && `，Elo 差 ${(r!.bots[0].elo!.rating - r!.bots[1].elo!.rating).toFixed(0)}`}
        </p>
      )}
    </section>
  );
}
