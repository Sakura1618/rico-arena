//! Ratings for a finished season.
//!
//! * 1v1: Bradley–Terry maximum likelihood on the Elo scale (400 · log10 odds), draws
//!   counted as half a win, the field's mean pinned to 1500. 95% intervals come from the
//!   inverse Fisher information. A season is a fixed batch of games, so a batch fit
//!   gives the same answer in any order (Glicko-2's rating periods would not).
//! * Free-for-all and teams: Weng–Lin Bayesian ratings with the Plackett–Luce model
//!   (Weng & Lin 2011, the model OpenSkill implements), applied in game order.

use serde::Serialize;

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
pub struct Elo {
    pub rating: f64,
    pub ci95: f64,
    pub games: u32,
}

/// `results`: (bot a, bot b, score of a: 1 win, 0.5 draw, 0 loss).
pub fn bradley_terry(bots: usize, results: &[(usize, usize, f64)]) -> Vec<Elo> {
    let mut games = vec![0u32; bots];
    let mut wins = vec![0f64; bots];
    // Pairwise game counts.
    let mut n = vec![vec![0f64; bots]; bots];
    for &(a, b, s) in results {
        games[a] += 1;
        games[b] += 1;
        wins[a] += s;
        wins[b] += 1.0 - s;
        n[a][b] += 1.0;
        n[b][a] += 1.0;
    }
    // A small prior (one draw against a 1500 virtual opponent) keeps unbeaten or winless
    // bots finite.
    const PRIOR: f64 = 1.0;
    let mut g = vec![1.0f64; bots]; // strengths, 10^(rating/400)
    for _ in 0..10_000 {
        let mut next = g.clone();
        let mut change = 0f64;
        for i in 0..bots {
            if games[i] == 0 {
                continue;
            }
            let mut denom = PRIOR / (g[i] + 1.0);
            for j in 0..bots {
                if n[i][j] > 0.0 {
                    denom += n[i][j] / (g[i] + g[j]);
                }
            }
            next[i] = (wins[i] + PRIOR * 0.5) / denom;
            change = change.max((next[i] / g[i]).ln().abs());
        }
        // Pin the geometric mean of rated bots to 1 (rating 1500).
        let rated: Vec<usize> = (0..bots).filter(|&i| games[i] > 0).collect();
        let mean = rated.iter().map(|&i| next[i].ln()).sum::<f64>() / rated.len().max(1) as f64;
        for &i in &rated {
            next[i] /= mean.exp();
        }
        g = next;
        if change < 1e-12 {
            break;
        }
    }
    let scale = 400.0 / std::f64::consts::LN_10;
    (0..bots)
        .map(|i| {
            // Fisher information of i's log-strength, others held fixed.
            let mut info = PRIOR * g[i] / (g[i] + 1.0).powi(2);
            for j in 0..bots {
                if n[i][j] > 0.0 {
                    info += n[i][j] * g[i] * g[j] / (g[i] + g[j]).powi(2);
                }
            }
            Elo {
                rating: 1500.0 + scale * g[i].ln(),
                ci95: 1.96 * scale / info.sqrt(),
                games: games[i],
            }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq)]
pub struct Skill {
    pub mu: f64,
    pub sigma: f64,
    pub games: u32,
}

impl Default for Skill {
    fn default() -> Self {
        Skill {
            mu: 25.0,
            sigma: 25.0 / 3.0,
            games: 0,
        }
    }
}

impl Skill {
    /// The conservative estimate used for ordering: mu - 3 sigma.
    pub fn ordinal(&self) -> f64 {
        self.mu - 3.0 * self.sigma
    }
}

const BETA: f64 = 25.0 / 6.0;
const KAPPA: f64 = 0.0001;

/// One Plackett–Luce update. `teams[t]` lists the players of team t, `rank[t]` its finish
/// (0 best, equal ranks tie).
pub fn plackett_luce(skills: &mut [Skill], teams: &[Vec<usize>], rank: &[u32]) {
    let k = teams.len();
    let mu: Vec<f64> = teams
        .iter()
        .map(|t| t.iter().map(|&p| skills[p].mu).sum())
        .collect();
    let var: Vec<f64> = teams
        .iter()
        .map(|t| t.iter().map(|&p| skills[p].sigma.powi(2)).sum())
        .collect();
    let c = var.iter().map(|v| v + BETA * BETA).sum::<f64>().sqrt();
    let e: Vec<f64> = mu.iter().map(|m| (m / c).exp()).collect();
    let sum_q: Vec<f64> = (0..k)
        .map(|q| (0..k).filter(|&s| rank[s] >= rank[q]).map(|s| e[s]).sum())
        .collect();
    let a: Vec<f64> = (0..k)
        .map(|q| (0..k).filter(|&s| rank[s] == rank[q]).count() as f64)
        .collect();
    let mut updates = Vec::with_capacity(k);
    for i in 0..k {
        let (mut omega, mut delta) = (0f64, 0f64);
        for q in 0..k {
            if rank[q] > rank[i] {
                continue;
            }
            let p = e[i] / sum_q[q];
            delta += p * (1.0 - p) / a[q];
            omega += if q == i { 1.0 - p } else { -p } / a[q];
        }
        let gamma = var[i].sqrt() / c;
        updates.push((omega * var[i] / c, delta * gamma * var[i] / (c * c)));
    }
    for (i, team) in teams.iter().enumerate() {
        let (omega, delta) = updates[i];
        for &p in team {
            let s = &mut skills[p];
            let share = s.sigma.powi(2) / var[i];
            s.mu += share * omega;
            s.sigma *= (1.0 - share * delta).max(KAPPA).sqrt();
            s.games += 1;
        }
    }
}

/// Wilson 95% interval of a proportion.
pub fn wilson(successes: f64, n: f64) -> (f64, f64) {
    if n <= 0.0 {
        return (0.0, 1.0);
    }
    let z = 1.96;
    let p = successes / n;
    let d = 1.0 + z * z / n;
    let c = p + z * z / (2.0 * n);
    let r = z * (p * (1.0 - p) / n + z * z / (4.0 * n * n)).sqrt();
    ((c - r) / d, (c + r) / d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bradley_terry_recovers_a_known_gap() {
        // a beats b 3 games in 4 (odds 3): a should sit 400·log10(3) ≈ 191 above b.
        let mut r = Vec::new();
        for k in 0..4000 {
            r.push((0, 1, if k % 4 == 3 { 0.0 } else { 1.0 }));
        }
        let e = bradley_terry(2, &r);
        assert!((e[0].rating - e[1].rating - 190.8).abs() < 1.0, "{e:?}");
        assert!((e[0].rating + e[1].rating - 3000.0).abs() < 1e-6);
        assert!(e[0].ci95 < 15.0 && e[0].games == 4000);
        // An unbeaten bot stays finite.
        let e = bradley_terry(2, &[(0, 1, 1.0); 10]);
        assert!(e[0].rating.is_finite() && e[0].rating > e[1].rating);
    }

    #[test]
    fn plackett_luce_moves_winners_up_and_shrinks_uncertainty() {
        let mut s = vec![Skill::default(); 4];
        let teams: Vec<Vec<usize>> = (0..4).map(|i| vec![i]).collect();
        for _ in 0..200 {
            plackett_luce(&mut s, &teams, &[0, 1, 2, 3]);
        }
        assert!(
            s[0].mu > s[1].mu && s[1].mu > s[2].mu && s[2].mu > s[3].mu,
            "{s:?}"
        );
        assert!(s.iter().all(|k| k.sigma < 25.0 / 3.0 && k.games == 200));
        // A tie moves nobody apart.
        let mut t = vec![Skill::default(); 2];
        plackett_luce(&mut t, &[vec![0], vec![1]], &[0, 0]);
        assert!((t[0].mu - t[1].mu).abs() < 1e-12);
    }

    #[test]
    fn wilson_interval_contains_the_rate() {
        let (lo, hi) = wilson(90.0, 100.0);
        assert!(lo < 0.9 && hi > 0.9 && lo > 0.82 && hi < 0.95);
    }
}
