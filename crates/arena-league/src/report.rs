//! Season report: ratings, head-to-head results and per-bot metrics with intervals.

use std::fmt::Write as _;

use serde::Serialize;

use crate::game::GameRecord;
use crate::rating::{bradley_terry, plackett_luce, wilson, Elo, Skill};
use crate::season::SeasonConfig;

/// Results in one mode. A win is finishing first alone (or with allies only); sharing first
/// place with an opponent is a draw, and every lower place a loss.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Tally {
    pub games: u32,
    pub wins: u32,
    pub draws: u32,
    pub losses: u32,
    pub win_rate: f64,
    pub win_ci95: (f64, f64),
}

impl Tally {
    fn add(&mut self, r: SeatResult) {
        self.games += 1;
        match r {
            SeatResult::Win => self.wins += 1,
            SeatResult::Draw => self.draws += 1,
            SeatResult::Loss => self.losses += 1,
        }
    }

    fn finish(&mut self) {
        self.win_rate = self.wins as f64 / self.games.max(1) as f64;
        self.win_ci95 = wilson(self.wins as f64, self.games as f64);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SeatResult {
    Win,
    Draw,
    Loss,
}

/// The result of `seat` in `g`, from the ranks. A forfeit ranks the faulting seats last and
/// the rest level, so when every seat forfeits each one has lost; the duel score (ratings,
/// head-to-head) then has no winner and counts the game as half each.
fn seat_result(g: &GameRecord, seat: usize) -> SeatResult {
    if g.ranks[seat] > 0 {
        return SeatResult::Loss;
    }
    let first_alone = (0..g.ranks.len()).all(|o| g.ranks[o] > 0 || g.sides[o] == g.sides[seat]);
    if first_alone && g.ranks.iter().any(|&r| r > 0) {
        SeatResult::Win
    } else {
        SeatResult::Draw
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct BotSummary {
    pub id: String,
    pub runtime: String,
    /// Games in all modes.
    pub games: u32,
    pub duel: Tally,
    pub ffa_results: Tally,
    pub elo: Option<Elo>,
    pub ffa: Option<Skill>,
    pub ffa_ordinal: Option<f64>,
    pub faults: u32,
    /// Mean seconds alive per game.
    pub survival_s: f64,
    pub shots_per_game: f64,
    /// Kills per shot fired.
    pub hit_rate: f64,
    /// Share of kills made with a rebounded bullet.
    pub bounce_kill_share: f64,
    /// Games in which it destroyed itself, per game.
    pub suicide_rate: f64,
    /// Budget use per decision, as microseconds of the reference machine (None in-process).
    pub compute_us_mean: Option<f64>,
    pub compute_us_max: Option<f64>,
    /// Real time per decision as the host saw it (IPC included): mean and slowest, µs.
    pub wall_us_mean: f64,
    pub wall_us_max: f64,
    pub skip_rate: f64,
}

#[derive(Serialize)]
pub struct Report {
    pub season: String,
    pub games: usize,
    pub seconds: f64,
    pub threads: usize,
    pub decisions: u64,
    pub bots: Vec<BotSummary>,
    /// `head_to_head[a][b]`: a's duel score against b (win 1, draw 0.5), and games played.
    pub head_to_head: Vec<Vec<(f64, u32)>>,
}

/// Units of the runtime's budget per microsecond, for converting usage.
fn per_us(runtime: &str, cfg: &SeasonConfig) -> Option<f64> {
    match runtime {
        "wasm" => Some(cfg.fuel_per_us as f64),
        "js" => Some(cfg.gas_per_us as f64),
        "python" => Some(1.0),
        _ => None,
    }
}

pub fn build(cfg: &SeasonConfig, games: &[GameRecord], seconds: f64, threads: usize) -> Report {
    let n = cfg.bots.len();
    let mut bots: Vec<BotSummary> = cfg
        .bots
        .iter()
        .map(|b| BotSummary {
            id: b.id.clone(),
            runtime: b.runtime.clone(),
            ..Default::default()
        })
        .collect();
    let mut h2h = vec![vec![(0f64, 0u32); n]; n];
    let mut duels = Vec::new();
    let mut skills = vec![Skill::default(); n];
    // Accumulators per bot.
    let (mut alive, mut shots, mut kills, mut bounce, mut suicides) = (
        vec![0u64; n],
        vec![0u64; n],
        vec![0u64; n],
        vec![0u64; n],
        vec![0u64; n],
    );
    let (mut used, mut used_max, mut decisions, mut skipped) =
        (vec![0u64; n], vec![0u64; n], vec![0u64; n], vec![0u64; n]);
    let (mut wall, mut wall_max) = (vec![0u64; n], vec![0u64; n]);
    let mut total_decisions = 0u64;

    for g in games {
        for (seat, &b) in g.entrants.iter().enumerate() {
            let s = &g.stats[seat];
            let summary = &mut bots[b];
            summary.games += 1;
            let result = seat_result(g, seat);
            match g.mode {
                "duel" => summary.duel.add(result),
                _ => summary.ffa_results.add(result),
            }
            summary.faults += g.faults.iter().any(|(f, _)| *f == seat) as u32;
            alive[b] += s.alive_ticks as u64;
            shots[b] += s.fired as u64;
            kills[b] += s.kills as u64;
            bounce[b] += s.bounce_kills as u64;
            suicides[b] += (s.suicides > 0) as u64;
            used[b] += s.used_total;
            used_max[b] = used_max[b].max(s.used_max);
            wall[b] += s.wall_us_total;
            wall_max[b] = wall_max[b].max(s.wall_us_max);
            decisions[b] += s.decisions as u64;
            skipped[b] += s.skipped as u64;
            total_decisions += s.decisions as u64;
        }
        match g.mode {
            "duel" => {
                let (a, b) = (g.entrants[0], g.entrants[1]);
                let score = match (seat_result(g, 0), seat_result(g, 1)) {
                    (SeatResult::Win, _) => 1.0,
                    (_, SeatResult::Win) => 0.0,
                    _ => 0.5,
                };
                duels.push((a, b, score));
                h2h[a][b].0 += score;
                h2h[a][b].1 += 1;
                h2h[b][a].0 += 1.0 - score;
                h2h[b][a].1 += 1;
            }
            _ => {
                let teams: Vec<Vec<usize>> = g.entrants.iter().map(|&b| vec![b]).collect();
                plackett_luce(&mut skills, &teams, &g.ranks);
            }
        }
    }
    let elo = bradley_terry(n, &duels);
    for (i, b) in bots.iter_mut().enumerate() {
        let gms = b.games.max(1) as f64;
        b.duel.finish();
        b.ffa_results.finish();
        b.elo = (elo[i].games > 0).then_some(elo[i]);
        b.ffa = (skills[i].games > 0).then_some(skills[i]);
        b.ffa_ordinal = b.ffa.map(|s| s.ordinal());
        b.survival_s = alive[i] as f64 / 60.0 / gms;
        b.shots_per_game = shots[i] as f64 / gms;
        b.hit_rate = kills[i] as f64 / shots[i].max(1) as f64;
        b.bounce_kill_share = bounce[i] as f64 / kills[i].max(1) as f64;
        b.suicide_rate = suicides[i] as f64 / gms;
        if let Some(u) = per_us(&b.runtime, cfg) {
            b.compute_us_mean = Some(used[i] as f64 / decisions[i].max(1) as f64 / u);
            b.compute_us_max = Some(used_max[i] as f64 / u);
        }
        b.skip_rate = skipped[i] as f64 / decisions[i].max(1) as f64;
        b.wall_us_mean = wall[i] as f64 / decisions[i].max(1) as f64;
        b.wall_us_max = wall_max[i] as f64;
    }
    for (a, row) in h2h.iter_mut().enumerate() {
        for (b, cell) in row.iter_mut().enumerate() {
            if a != b && cell.1 > 0 {
                cell.0 /= cell.1 as f64;
            }
        }
    }
    Report {
        season: cfg.name.clone(),
        games: games.len(),
        seconds,
        threads,
        decisions: total_decisions,
        bots,
        head_to_head: h2h,
    }
}

fn pct(x: f64) -> String {
    format!("{:.1}%", 100.0 * x)
}

pub fn markdown(r: &Report) -> String {
    let mut o = String::new();
    let _ = writeln!(o, "# 赛季报告：{}\n", r.season);
    let _ = writeln!(
        o,
        "{} 局，{} 线程，用时 {:.1} 秒（{:.0} 局/秒），共 {} 次 bot 决策。\n",
        r.games,
        r.threads,
        r.seconds,
        r.games as f64 / r.seconds.max(1e-9),
        r.decisions
    );
    let mut order: Vec<usize> = (0..r.bots.len()).collect();
    order.sort_by(|&a, &b| {
        let key = |i: usize| r.bots[i].elo.map_or(f64::MIN, |e| e.rating);
        key(b).total_cmp(&key(a))
    });
    if r.bots.iter().any(|b| b.elo.is_some()) {
        let _ = writeln!(
            o,
            "## 1v1 评分\n\nBradley–Terry 最大似然，Elo 刻度，平局算半胜，全场平均 1500。\n"
        );
        let _ = writeln!(
            o,
            "| bot | 运行时 | Elo | 95% 区间 | 局数 | 胜 | 平 | 负 | 胜率（95% 区间） |"
        );
        let _ = writeln!(o, "| --- | --- | --- | --- | --- | --- | --- | --- | --- |");
        for &i in &order {
            let b = &r.bots[i];
            let Some(e) = b.elo else { continue };
            let d = &b.duel;
            let _ = writeln!(
                o,
                "| {} | {} | {:.0} | ±{:.0} | {} | {} | {} | {} | {}（{}～{}） |",
                b.id,
                b.runtime,
                e.rating,
                e.ci95,
                d.games,
                d.wins,
                d.draws,
                d.losses,
                pct(d.win_rate),
                pct(d.win_ci95.0),
                pct(d.win_ci95.1)
            );
        }
        let _ = writeln!(
            o,
            "\n## 对阵矩阵\n\n行对列的 1v1 得分率（胜 1，平 0.5）。\n"
        );
        let ids: Vec<&str> = order.iter().map(|&i| r.bots[i].id.as_str()).collect();
        let _ = writeln!(o, "| | {} |", ids.join(" | "));
        let _ = writeln!(o, "|{}", " --- |".repeat(ids.len() + 1));
        for &a in &order {
            let cells: Vec<String> = order
                .iter()
                .map(|&b| {
                    let (s, n) = r.head_to_head[a][b];
                    if a == b || n == 0 {
                        "—".into()
                    } else {
                        pct(s)
                    }
                })
                .collect();
            let _ = writeln!(o, "| {} | {} |", r.bots[a].id, cells.join(" | "));
        }
    }
    if r.bots.iter().any(|b| b.ffa.is_some()) {
        let _ = writeln!(
            o,
            "\n## 混战评分\n\nWeng–Lin（Plackett–Luce），按名次更新；排序用 μ − 3σ。胜是独得第一，和对手并列第一算平。\n"
        );
        let _ = writeln!(
            o,
            "| bot | μ | σ | μ − 3σ | 局数 | 胜 | 平 | 负 | 胜率（95% 区间） |"
        );
        let _ = writeln!(o, "| --- | --- | --- | --- | --- | --- | --- | --- | --- |");
        let mut ffa: Vec<usize> = (0..r.bots.len())
            .filter(|&i| r.bots[i].ffa.is_some())
            .collect();
        ffa.sort_by(|&a, &b| {
            r.bots[b]
                .ffa_ordinal
                .unwrap()
                .total_cmp(&r.bots[a].ffa_ordinal.unwrap())
        });
        for i in ffa {
            let s = r.bots[i].ffa.unwrap();
            let t = &r.bots[i].ffa_results;
            let _ = writeln!(
                o,
                "| {} | {:.2} | {:.2} | {:.2} | {} | {} | {} | {} | {}（{}～{}） |",
                r.bots[i].id,
                s.mu,
                s.sigma,
                s.ordinal(),
                s.games,
                t.wins,
                t.draws,
                t.losses,
                pct(t.win_rate),
                pct(t.win_ci95.0),
                pct(t.win_ci95.1)
            );
        }
    }
    let _ = writeln!(
        o,
        "\n## 每局指标\n\n全部模式合计。算力是运行时自己的计量（fuel、gas 或 Python 自测时间）按参考机微秒折算，进程内的内置 bot 不计；实耗是宿主看到的每次决策真实耗时，含进程间通信。\n"
    );
    let _ = writeln!(o, "| bot | 存活（秒/局） | 开火（发/局） | 命中率 | 反弹击杀占比 | 自杀率 | 算力均值（µs） | 算力峰值（µs） | 实耗均值（µs） | 实耗峰值（µs） | 跳拍率 | 判负 |");
    let _ = writeln!(
        o,
        "| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |"
    );
    for &i in &order {
        let b = &r.bots[i];
        let us = |v: Option<f64>| v.map_or("—".into(), |x| format!("{x:.1}"));
        let _ = writeln!(
            o,
            "| {} | {:.1} | {:.1} | {} | {} | {} | {} | {} | {:.1} | {:.0} | {} | {} |",
            b.id,
            b.survival_s,
            b.shots_per_game,
            pct(b.hit_rate),
            pct(b.bounce_kill_share),
            pct(b.suicide_rate),
            us(b.compute_us_mean),
            us(b.compute_us_max),
            b.wall_us_mean,
            b.wall_us_max,
            pct(b.skip_rate),
            b.faults
        );
    }
    o
}
