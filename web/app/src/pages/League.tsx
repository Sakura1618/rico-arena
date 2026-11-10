// 联赛与排行榜: bots (found in the repository or uploaded), seasons created and played on
// the local server, the ladder with 95% intervals, head-to-head matrix, per-bot metrics,
// and every game's replay.
import { useEffect, useMemo, useState } from 'react';
import { api, type BotInfo, type GameRecord, type SeasonDetail, type SeasonSummary } from '../api/client';
import { go, liveChannel, pendingReplay, useServer } from '../state';

const RUNTIME_LABEL: Record<string, string> = { builtin: '内置', wasm: 'WASM', js: 'JS/TS', python: 'Python', policy: '策略' };
const SOURCE_LABEL: Record<string, string> = { builtin: '内置', sdk: 'SDK 基线', model: '存档策略', run: '训练检查点', upload: '上传' };
const STATUS_LABEL: Record<string, string> = { queued: '排队中', running: '进行中', done: '已完成', failed: '失败' };

export function NeedServer({ what }: { what: string }) {
  return (
    <div className="page">
      <div className="notice">
        <p style={{ marginTop: 0 }}>
          <strong>{what}需要本地服务。</strong> 对战和回放不需要。
        </p>
        <p>在仓库根目录启动：</p>
        <p>
          <code>cargo run --release -p arena-server</code>
        </p>
        <p style={{ marginBottom: 0 }}>然后打开 <code>http://127.0.0.1:8770/</code>。</p>
      </div>
    </div>
  );
}

const pct = (x: number) => `${(x * 100).toFixed(1)}%`;

export function League() {
  const info = useServer();
  const [bots, setBots] = useState<BotInfo[]>([]);
  const [seasons, setSeasons] = useState<SeasonSummary[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const refresh = () => {
    api.bots().then(setBots).catch((e) => setError(String(e.message)));
    api.seasons().then((s) => {
      setSeasons(s);
      setSelected((cur) => cur ?? s.find((x) => x.kind !== 'match')?.id ?? s[0]?.id ?? null);
    });
  };
  useEffect(() => {
    if (!info) return;
    refresh();
    const live = liveChannel();
    return live?.on((m) => {
      if (m.type === 'season') setSeasons((ss) => ss.map((s) => (s.id === m.id ? { ...s, status: m.status, done: m.done, games: m.games, error: m.error } : s)));
      if (m.type === 'season' && (m.status === 'done' || m.status === 'failed')) api.seasons().then(setSeasons);
      if (m.type === 'bots') api.bots().then(setBots);
    });
  }, [info]);

  if (!info) return <NeedServer what="联赛" />;
  return (
    <div className="page stack" data-page="league">
      {error && <p className="error">{error}</p>}
      <div className="cols">
        <NewSeason
          bots={bots}
          onCreated={(s) => {
            setSeasons((ss) => [s, ...ss]);
            setSelected(s.id);
          }}
        />
        <section className="panel" aria-label="赛季列表">
          <h2>赛季</h2>
          {seasons.length === 0 ? (
            <p className="muted small">还没有赛季。左边选好 bot 就能开一个。</p>
          ) : (
            <div className="list" data-testid="season-list">
              {seasons.map((s) => (
                <button key={s.id} className="item ghost" aria-selected={s.id === selected} onClick={() => setSelected(s.id)} style={{ width: '100%', textAlign: 'left' }}>
                  <span className="grow">
                    {s.name}
                    {s.kind === 'match' && <span className="muted small"> · 检查点对战</span>}
                    <br />
                    <span className="muted small">{s.bots.length} 个 bot · {s.games} 局 · {s.created.slice(0, 16).replace('T', ' ')}</span>
                  </span>
                  <span className="small" style={{ minWidth: 92, textAlign: 'right' }}>
                    {STATUS_LABEL[s.status]}
                    {s.status === 'running' && (
                      <span className="progress" style={{ display: 'block', marginTop: 4 }}>
                        <span style={{ width: `${(s.done / Math.max(1, s.games)) * 100}%` }} />
                      </span>
                    )}
                  </span>
                </button>
              ))}
            </div>
          )}
        </section>
      </div>
      {selected && <Season id={selected} key={selected} summary={seasons.find((s) => s.id === selected)} />}
      <Bots bots={bots} onChange={refresh} />
    </div>
  );
}

function NewSeason({ bots, onCreated }: { bots: BotInfo[]; onCreated: (s: SeasonSummary) => void }) {
  const [name, setName] = useState('');
  const [chosen, setChosen] = useState<Set<string>>(new Set());
  const [perPair, setPerPair] = useState(40);
  const [symmetric, setSymmetric] = useState(true);
  const [weapons, setWeapons] = useState(true);
  const [ffa, setFfa] = useState(0);
  const [decideUs, setDecideUs] = useState(1000);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const ids = [...chosen];
  const pairs = (ids.length * (ids.length - 1)) / 2;
  const duelGames = 2 * Math.floor((perPair * pairs) / 2);
  const total = duelGames + (ids.length >= 4 ? ffa : 0);

  async function create() {
    setBusy(true);
    setError(null);
    try {
      const s = await api.createSeason({
        name: name.trim() || `赛季 ${new Date().toLocaleString('zh-CN', { hour12: false })}`,
        bots: ids,
        duel: duelGames > 0 ? { games: duelGames, symmetric, weapons } : undefined,
        ffa: ids.length >= 4 && ffa > 0 ? { games: ffa, weapons } : undefined,
        budget_us: { decide: decideUs, start: decideUs * 100 },
      });
      onCreated(s);
      setName('');
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="panel" aria-label="新赛季">
      <h2>新赛季</h2>
      <div className="stack" style={{ gap: 10 }}>
        <label className="field">
          名称
          <input type="text" id="season-name" value={name} placeholder="例如：第一周积分赛" onChange={(e) => setName(e.target.value)} />
        </label>
        <div className="field">
          参赛 bot（{ids.length} 个）
          <div className="list" style={{ maxHeight: 220, overflow: 'auto' }}>
            {bots.map((b) => (
              <label key={b.id} className="item" style={{ cursor: 'pointer' }}>
                <span className="row" style={{ gap: 8, minWidth: 0 }}>
                  <input
                    type="checkbox"
                    data-bot={b.id}
                    disabled={b.available === false}
                    title={b.reason}
                    checked={chosen.has(b.id)}
                    onChange={(e) => {
                      const s = new Set(chosen);
                      if (e.target.checked) s.add(b.id);
                      else s.delete(b.id);
                      setChosen(s);
                    }}
                  />
                  <span className="mono small" style={{ overflow: 'hidden', textOverflow: 'ellipsis' }}>{b.id}</span>
                </span>
                <span className="muted small" title={b.reason}>{RUNTIME_LABEL[b.runtime] ?? b.runtime} · {b.available === false ? '本机不可用' : SOURCE_LABEL[b.source] ?? b.source}</span>
              </label>
            ))}
          </div>
        </div>
        <div className="grid2">
          <label className="field">
            每对 1v1 局数
            <input type="number" id="per-pair" min={0} max={2000} step={2} value={perPair} onChange={(e) => setPerPair(Math.max(0, Number(e.target.value)))} />
          </label>
          <label className="field">
            四人混战局数
            <input type="number" id="ffa-games" min={0} max={20000} value={ffa} disabled={ids.length < 4} onChange={(e) => setFfa(Math.max(0, Number(e.target.value)))} />
          </label>
          <label className="field">
            每次决策算力（µs）
            <input type="number" min={100} max={100000} value={decideUs} onChange={(e) => setDecideUs(Math.max(100, Number(e.target.value)))} />
          </label>
          <label className="inline" style={{ alignSelf: 'end' }}>
            <input type="checkbox" checked={symmetric} onChange={(e) => setSymmetric(e.target.checked)} /> 1v1 用对称地图
          </label>
          <label className="inline" style={{ alignSelf: 'end' }}>
            <input type="checkbox" id="season-weapons" checked={weapons} onChange={(e) => setWeapons(e.target.checked)} /> 道具箱与武器
          </label>
        </div>
        <p className="muted small" style={{ margin: 0 }}>
          共 {total} 局：{pairs} 个配对，每局都配一局交换座位的同种子对局。
        </p>
        <div className="row">
          <button className="primary" id="create-season" disabled={busy || ids.length < 2 || total === 0} onClick={create}>
            {busy ? '创建中…' : '开赛'}
          </button>
          {error && <span className="error small">{error}</span>}
        </div>
      </div>
    </section>
  );
}

function Season({ id, summary }: { id: string; summary?: SeasonSummary }) {
  const [d, setD] = useState<SeasonDetail | null>(null);
  const [games, setGames] = useState<{ total: number; games: GameRecord[] }>({ total: 0, games: [] });
  const [page, setPage] = useState(0);
  const status = summary?.status;
  useEffect(() => {
    api.season(id).then(setD).catch(() => setD(null));
  }, [id, status]);
  useEffect(() => {
    if (status === 'done') api.games(id, page * 50, 50).then(setGames).catch(() => {});
  }, [id, status, page]);
  const r = d?.ratings;
  const names = useMemo(() => (d?.config as { bots?: { id: string }[] } | undefined)?.bots?.map((b) => b.id) ?? [], [d]);
  if (!d) return null;
  const ladder = r ? [...r.bots.map((b, i) => ({ ...b, i }))].sort((a, b) => (b.elo?.rating ?? -1e9) - (a.elo?.rating ?? -1e9)) : [];
  const eloLo = Math.min(...ladder.map((b) => (b.elo ? b.elo.rating - b.elo.ci95 : 1500)), 1400);
  const eloHi = Math.max(...ladder.map((b) => (b.elo ? b.elo.rating + b.elo.ci95 : 1500)), 1600);
  const x = (v: number) => `${((v - eloLo) / (eloHi - eloLo)) * 100}%`;
  const hasFfa = r?.bots.some((b) => b.ffa_results.games > 0);

  async function openReplay(g: GameRecord) {
    const bytes = new Uint8Array(await api.seasonReplay(id, g.index));
    pendingReplay.set({ title: `${d!.name} · 第 ${g.index} 局`, bytes });
    go('replay');
  }

  return (
    <section className="panel" aria-label="赛季结果" data-testid="season-detail">
      <h2>
        {d.name} · {STATUS_LABEL[summary?.status ?? d.status]}
        {d.seconds ? ` · ${d.games} 局用时 ${d.seconds.toFixed(1)} s` : ''}
      </h2>
      {(summary?.status ?? d.status) === 'running' && (
        <div className="progress" style={{ marginBottom: 12 }}>
          <span style={{ width: `${((summary?.done ?? 0) / Math.max(1, d.games)) * 100}%` }} />
        </div>
      )}
      {d.error && <p className="error small">{d.error}</p>}
      {r && (
        <div className="stack">
          <div className="table-wrap">
            <table className="data" data-testid="ladder">
              <thead>
                <tr>
                  <th>名次</th>
                  <th>bot</th>
                  <th className="r">Elo</th>
                  <th>95% 区间</th>
                  <th className="r">1v1 胜/平/负</th>
                  <th className="r">胜率</th>
                  {hasFfa && <th className="r">混战评分</th>}
                </tr>
              </thead>
              <tbody>
                {ladder.map((b, k) => (
                  <tr key={b.id}>
                    <td className="num">{k + 1}</td>
                    <td className="mono">{b.id}</td>
                    <td className="r num">{b.elo ? b.elo.rating.toFixed(0) : '—'}</td>
                    <td>
                      {b.elo && (
                        <div className="ci" title={`${(b.elo.rating - b.elo.ci95).toFixed(0)} ～ ${(b.elo.rating + b.elo.ci95).toFixed(0)}`}>
                          <span style={{ left: x(b.elo.rating - b.elo.ci95), width: `calc(${x(b.elo.rating + b.elo.ci95)} - ${x(b.elo.rating - b.elo.ci95)})` }} />
                          <i style={{ left: x(b.elo.rating) }} />
                        </div>
                      )}
                    </td>
                    <td className="r num">{b.duel.wins}/{b.duel.draws}/{b.duel.losses}</td>
                    <td className="r num" title={`95%：${pct(b.duel.win_ci95[0])}～${pct(b.duel.win_ci95[1])}`}>{b.duel.games ? pct(b.duel.win_rate) : '—'}</td>
                    {hasFfa && <td className="r num" title={b.ffa ? `μ ${b.ffa.mu.toFixed(1)} σ ${b.ffa.sigma.toFixed(2)}` : ''}>{b.ffa_ordinal !== null ? b.ffa_ordinal.toFixed(1) : '—'}</td>}
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
          <div className="cols">
            <div className="table-wrap">
              <table className="data matrix" data-testid="matrix">
                <caption className="muted small" style={{ textAlign: 'left', paddingBottom: 6 }}>对阵矩阵：行对列的 1v1 得分率（胜 1，平 0.5）</caption>
                <thead>
                  <tr>
                    <th />
                    {r.bots.map((b) => (
                      <th key={b.id} className="mono small" title={b.id}>{b.id.length > 10 ? b.id.slice(0, 9) + '…' : b.id}</th>
                    ))}
                  </tr>
                </thead>
                <tbody>
                  {r.bots.map((a, i) => (
                    <tr key={a.id}>
                      <th className="mono small">{a.id}</th>
                      {r.head_to_head[i].map(([s, n], j) => (
                        <td key={j} className="cell num" style={i === j || !n ? {} : { background: `color-mix(in srgb, ${s >= 0.5 ? 'var(--ok)' : 'var(--danger)'} ${Math.round(Math.abs(s - 0.5) * 140)}%, transparent)` }} title={n ? `${n} 局` : ''}>
                          {i === j || !n ? '' : `${Math.round(s * 100)}`}
                        </td>
                      ))}
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
            <div className="table-wrap">
              <table className="data">
                <caption className="muted small" style={{ textAlign: 'left', paddingBottom: 6 }}>每局指标（全部模式）</caption>
                <thead>
                  <tr>
                    <th>bot</th>
                    <th className="r">存活 s</th>
                    <th className="r">开火/局</th>
                    <th className="r">命中率</th>
                    <th className="r">反弹击杀</th>
                    <th className="r">自毁率</th>
                    <th className="r">算力 µs</th>
                    <th className="r">跳拍</th>
                  </tr>
                </thead>
                <tbody>
                  {r.bots.map((b) => (
                    <tr key={b.id}>
                      <td className="mono">{b.id}</td>
                      <td className="r num">{b.survival_s.toFixed(1)}</td>
                      <td className="r num">{b.shots_per_game.toFixed(1)}</td>
                      <td className="r num">{pct(b.hit_rate)}</td>
                      <td className="r num">{pct(b.bounce_kill_share)}</td>
                      <td className="r num">{pct(b.suicide_rate)}</td>
                      <td className="r num">{b.compute_us_mean !== null ? b.compute_us_mean.toFixed(0) : '—'}</td>
                      <td className="r num">{pct(b.skip_rate)}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
          <div>
            <div className="row" style={{ justifyContent: 'space-between' }}>
              <span className="muted small">对局 {games.total} 局，点一行看回放</span>
              <span className="row">
                <button className="ghost" disabled={page === 0} onClick={() => setPage(page - 1)}>上一页</button>
                <span className="small num">{page + 1} / {Math.max(1, Math.ceil(games.total / 50))}</span>
                <button className="ghost" disabled={(page + 1) * 50 >= games.total} onClick={() => setPage(page + 1)}>下一页</button>
              </span>
            </div>
            <div className="table-wrap">
              <table className="data" data-testid="games">
                <thead>
                  <tr>
                    <th className="r">#</th>
                    <th>模式</th>
                    <th>座位</th>
                    <th>结果</th>
                    <th className="r">时长</th>
                  </tr>
                </thead>
                <tbody>
                  {games.games.map((g) => (
                    <tr key={g.index} className="click" onClick={() => openReplay(g)}>
                      <td className="r num">{g.index}</td>
                      <td>{g.mode === 'duel' ? '1v1' : '混战'}</td>
                      <td className="mono small">{g.entrants.map((e) => names[e]).join(' · ')}</td>
                      <td className="small">{g.faults.length ? `判负：${g.faults.map(([s]) => names[g.entrants[s]]).join('、')}` : g.outcome >= 0 ? `${names[g.entrants[g.outcome]] ?? g.outcome + 1} 胜` : '平局'}</td>
                      <td className="r num">{(g.ticks / 60).toFixed(1)} s</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        </div>
      )}
    </section>
  );
}

function Bots({ bots, onChange }: { bots: BotInfo[]; onChange: () => void }) {
  const [file, setFile] = useState<File | null>(null);
  const [id, setId] = useState('');
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const ext = file?.name.split('.').pop()?.toLowerCase() ?? '';
  const runtime = ext === 'wasm' ? 'wasm' : ext === 'py' ? 'python' : ext === 'policy' ? 'policy' : ['js', 'mjs', 'ts'].includes(ext) ? 'js' : '';

  async function upload() {
    if (!file || !runtime) return;
    setBusy(true);
    setError(null);
    try {
      await api.addBot(id || file.name.replace(/\.[^.]+$/, '').toLowerCase().replace(/[^a-z0-9._-]/g, '-'), runtime, file.name, await file.arrayBuffer());
      setFile(null);
      setId('');
      onChange();
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e));
    } finally {
      setBusy(false);
    }
  }

  return (
    <section className="panel" aria-label="bot 管理">
      <h2>bot 管理</h2>
      <div className="stack">
        <div className="row">
          <input type="file" accept=".wasm,.js,.mjs,.ts,.py,.policy" onChange={(e) => setFile(e.target.files?.[0] ?? null)} />
          <input type="text" placeholder="编号（默认取文件名）" value={id} onChange={(e) => setId(e.target.value)} style={{ width: 200 }} />
          <button disabled={!file || !runtime || busy} onClick={upload}>{busy ? '上传中…' : '上传'}</button>
          {file && !runtime && <span className="error small">支持 .wasm、.js、.ts、.py、.policy</span>}
          {error && <span className="error small">{error}</span>}
        </div>
        <p className="muted small" style={{ margin: 0 }}>写 bot 的方法见 <code>docs/ai/bots.md</code>。上传的 bot 在本地服务里运行，有算力计量；训练策略在页面里运行。WebAssembly 和 JavaScript bot 在沙箱里运行；Python bot 没有沙箱，能读写这台电脑上的文件，只上传你信任的 Python 代码。</p>
        <div className="table-wrap">
          <table className="data" data-testid="bots">
            <thead>
              <tr>
                <th>编号</th>
                <th>运行时</th>
                <th>来源</th>
                <th>版本</th>
                <th className="r">大小</th>
                <th>说明</th>
                <th />
              </tr>
            </thead>
            <tbody>
              {bots.map((b) => (
                <tr key={b.id}>
                  <td className="mono">{b.id}</td>
                  <td>{RUNTIME_LABEL[b.runtime] ?? b.runtime}</td>
                  <td>{SOURCE_LABEL[b.source] ?? b.source}</td>
                  <td className="mono small">{b.version}</td>
                  <td className="r num">{b.size ? `${(b.size / 1024).toFixed(0)} KB` : '—'}</td>
                  <td className="small muted">{b.note}{b.available === false && <div className="error">{b.reason}</div>}</td>
                  <td>{b.source === 'upload' && <button className="ghost" onClick={() => api.deleteBot(b.id).then(onChange)}>删除</button>}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </div>
    </section>
  );
}
