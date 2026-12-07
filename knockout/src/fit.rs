use crate::types::{ConfirmedVote, Key};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::Path;

/// bt.py's knobs. `rep_cap` is the backstop bt.py leaves to the protocol:
/// 0 = off (bt.py parity); when set and the cap is reached with the gap still
/// open, the leader wins instead of scheduling yet another murky pair.
#[derive(Clone)]
pub struct FitOptions {
    pub gate: f64,
    pub se_floor: f64,
    pub min_reps: usize,
    pub rep_cap: usize,
}

impl Default for FitOptions {
    fn default() -> Self {
        FitOptions {
            gate: 2.5,
            se_floor: 0.15,
            min_reps: 2,
            rep_cap: 0,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct RankedEntry {
    pub rank: usize,
    pub label: String,
    pub ci: [f64; 2],
}

#[derive(Debug, Serialize)]
pub struct TopGap {
    pub gap: f64,
    pub se_gap: f64,
    pub z: f64,
}

/// The fit result — bt.py's --json shape (field order matches its insertion
/// order), plus `rep_cap_reached` when the backstop fired.
#[derive(Debug, Serialize)]
pub struct FitResult {
    pub theta: BTreeMap<String, f64>,
    pub se: BTreeMap<String, f64>,
    pub games: BTreeMap<String, u32>,
    pub ranking: Vec<RankedEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub top_gap: Option<TopGap>,
    pub decision: String,
    pub next_pair: Option<[String; 2]>,
    #[serde(skip_serializing_if = "is_false")]
    pub rep_cap_reached: bool,
}

fn is_false(b: &bool) -> bool {
    !b
}

/// Round like Python's round(x, dp): correctly rounded to dp decimals,
/// ties-to-even on the exact binary value (same rule Rust's formatter uses).
fn r(x: f64, dp: usize) -> f64 {
    format!("{:.*}", dp, x).parse().expect("round trip")
}

/// Zermelo MM iteration with a symmetric prior (1 virtual comparison against
/// an average opponent) so thin/undefeated arms stay finite. In-place sweep
/// over alphabetically sorted labels, recenter after the convergence check —
/// bt.py's exact iteration, Gauss-Seidel and all; the fixtures pin it.
pub fn zermelo(
    wins: &BTreeMap<String, f64>,
    n: &BTreeMap<String, u32>,
    prior: f64,
    iters: usize,
) -> BTreeMap<String, f64> {
    let labels: Vec<String> = wins.keys().cloned().collect();
    let mut theta: BTreeMap<String, f64> = wins.keys().map(|l| (l.clone(), 0.0)).collect();
    for _ in 0..iters {
        for l in &labels {
            let mut denom = 0.0;
            for m in &labels {
                if m == l {
                    continue;
                }
                denom += n[m] as f64 * (theta[m] - theta[l]).exp()
                    / (theta[l].exp() + theta[m].exp());
            }
            let num = wins[l] + prior / 2.0;
            let den = denom + prior / 2.0;
            theta.insert(l.clone(), (num.max(1e-12) / den.max(1e-12)).ln());
        }
        let mean: f64 = theta.values().sum::<f64>() / theta.len() as f64;
        if theta.values().map(|v| (v - mean).abs()).fold(0.0, f64::max) < 1e-10 {
            break;
        }
        for v in theta.values_mut() {
            *v -= mean;
        }
    }
    theta
}

/// Per-label SE via Fisher information: I_ll = sum_m n_lm * p_lm * (1 - p_lm).
pub fn se_per_label(n: &BTreeMap<String, u32>, theta: &BTreeMap<String, f64>) -> BTreeMap<String, f64> {
    let labels: Vec<String> = theta.keys().cloned().collect();
    let p = |lm: &str, ml: &str| {
        theta[lm].exp() / (theta[lm].exp() + theta[ml].exp())
    };
    let mut se = BTreeMap::new();
    for l in &labels {
        let mut info = 0.0;
        for m in &labels {
            if m == l {
                continue;
            }
            let p = p(l, m);
            info += n[m] as f64 * p * (1.0 - p);
        }
        se.insert(l.clone(), 1.0 / info.max(1e-12).sqrt());
    }
    se
}

#[derive(Debug)]
pub enum FitError {
    NoVotes,
    Phantom {
        game: usize,
        a: String,
        b: String,
    },
    WinnerNotInPair {
        game: usize,
        winner: String,
        a: String,
        b: String,
    },
}

impl std::fmt::Display for FitError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            FitError::NoVotes => write!(f, "no confirmed votes"),
            FitError::Phantom { game, a, b } => write!(
                f,
                "vote {game}: blind ids '{a}'/'{b}' not in key — game not in the schedule?"
            ),
            FitError::WinnerNotInPair { game, winner, a, b } => write!(
                f,
                "vote {game}: winner '{winner}' not in pair ({a},{b})"
            ),
        }
    }
}

impl std::error::Error for FitError {}

/// Parse votes.jsonl: confirmed games only (bt.py format), last line per game
/// wins (the ledger may re-record), blank lines skipped.
pub fn load_votes(path: &Path) -> Result<Vec<ConfirmedVote>, String> {
    let mut by_game: BTreeMap<usize, ConfirmedVote> = BTreeMap::new();
    for v in crate::read_jsonl::<ConfirmedVote>(path, "votes")? {
        by_game.insert(v.game, v);
    }
    Ok(by_game.into_values().collect())
}

fn unseal<'a>(key: Option<&'a Key>, l: &'a str) -> &'a str {
    key.and_then(|k| k.get(l))
        .map(|s| s.as_str())
        .unwrap_or(l)
}

/// The whole algorithm: unseal, guard, count, Zermelo, SEs, stop rules.
pub fn run(
    votes: &[ConfirmedVote],
    key: Option<&Key>,
    opts: &FitOptions,
) -> Result<FitResult, FitError> {
    // bt.py guards only when a key is present and non-empty
    let guard = key.is_some_and(|k| !k.is_empty());

    let mut wins: BTreeMap<String, f64> = BTreeMap::new();
    let mut n: BTreeMap<String, u32> = BTreeMap::new();
    let mut games_seen: BTreeMap<String, u32> = BTreeMap::new();
    for v in votes.iter().filter(|v| v.confirmed) {
        if guard {
            let k = key.unwrap();
            if !k.contains_key(&v.a) || !k.contains_key(&v.b) {
                return Err(FitError::Phantom {
                    game: v.game,
                    a: v.a.clone(),
                    b: v.b.clone(),
                });
            }
        }
        let a = unseal(key, &v.a).to_string();
        let b = unseal(key, &v.b).to_string();
        let w = if v.winner == "TIE" {
            "TIE".to_string()
        } else {
            unseal(key, &v.winner).to_string()
        };
        for l in [&a, &b] {
            wins.entry(l.clone()).or_insert(0.0);
            n.entry(l.clone()).or_insert(0);
            games_seen.entry(l.clone()).or_insert(0);
        }
        *n.entry(a.clone()).or_insert(0) += 1;
        *n.entry(b.clone()).or_insert(0) += 1;
        if w == "TIE" {
            *wins.entry(a.clone()).or_insert(0.0) += 0.5;
            *wins.entry(b.clone()).or_insert(0.0) += 0.5;
        } else if w == a || w == b {
            *wins.entry(w.clone()).or_insert(0.0) += 1.0;
        } else {
            return Err(FitError::WinnerNotInPair {
                game: v.game,
                winner: w,
                a,
                b,
            });
        }
        *games_seen.entry(a.clone()).or_insert(0) += 1;
        *games_seen.entry(b.clone()).or_insert(0) += 1;
    }
    if wins.is_empty() {
        return Err(FitError::NoVotes);
    }

    let theta = zermelo(&wins, &n, 1.0, 200);
    let se = se_per_label(&n, &theta);

    // ranked: alphabetical labels, stable sort by theta descending (bt.py's
    // sorted(labels, key=lambda l: -theta[l]))
    let mut ranked: Vec<(String, f64)> = theta.iter().map(|(l, t)| (l.clone(), *t)).collect();
    ranked.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());

    let result_theta: BTreeMap<String, f64> = ranked.iter().map(|(l, t)| (l.clone(), r(*t, 4))).collect();
    let result_se: BTreeMap<String, f64> = ranked.iter().map(|(l, _)| {
        let s = se[l];
        (l.clone(), r(s, 4))
    })
    .collect();

    let ranking: Vec<RankedEntry> = ranked
        .iter()
        .enumerate()
        .map(|(i, (l, t))| RankedEntry {
            rank: i + 1,
            label: l.clone(),
            ci: [r(t - 1.96 * se[l], 3), r(t + 1.96 * se[l], 3)],
        })
        .collect();

    let seen = |l: &str| games_seen.get(l).copied().unwrap_or(0);
    let (mut decision, mut next_pair, mut top_gap, mut rep_cap_reached) =
        (String::from("CONTINUE"), None, None, false);

    if ranked.iter().map(|(l, _)| seen(l)).min().unwrap() < opts.min_reps as u32 {
        // under-replicated: next murkiest pair among them (bt.py: first
        // lexicographic combination of the under-replicated, ranked order)
        let cand: Vec<&String> = ranked
            .iter()
            .filter(|(l, _)| seen(l) < opts.min_reps as u32)
            .map(|(l, _)| l)
            .collect();
        let mut combos: Vec<(&String, &String)> = Vec::new();
        for i in 0..cand.len() {
            for j in i + 1..cand.len() {
                combos.push((cand[i], cand[j]));
            }
        }
        combos.sort();
        next_pair = combos.first().map(|(a, b)| [a.to_string(), b.to_string()]);
    } else {
        let (top, second) = (&ranked[0].0, &ranked[1].0);
        let gap = theta[top] - theta[second];
        let se_gap = (se[top] * se[top] + se[second] * se[second]).sqrt();
        top_gap = Some(TopGap {
            gap: r(gap, 4),
            se_gap: r(se_gap, 4),
            z: r(gap / se_gap, 2),
        });
        if gap > opts.gate * se_gap {
            decision = format!("WIN {top}");
        } else if se_gap < opts.se_floor {
            decision = format!("TIE {top} ~ {second}");
        } else if opts.rep_cap > 0
            && games_seen.values().max().copied().unwrap_or(0) >= opts.rep_cap as u32
        {
            decision = format!("WIN {top}");
            rep_cap_reached = true;
        } else {
            // next murkiest pair still in play: the top half (plus one)
            let in_play: Vec<&String> = ranked
                .iter()
                .take(std::cmp::max(2, ranked.len() / 2 + 1))
                .map(|(l, _)| l)
                .collect();
            let mut combos: Vec<(&String, &String)> = Vec::new();
            for i in 0..in_play.len() {
                for j in i + 1..in_play.len() {
                    combos.push((in_play[i], in_play[j]));
                }
            }
            combos.sort_by(|a, b| {
                (theta[a.0] - theta[b.0])
                    .abs()
                    .partial_cmp(&(theta[a.1] - theta[b.1]).abs())
                    .unwrap()
            });
            next_pair = combos.first().map(|(a, b)| [a.to_string(), b.to_string()]);
        }
    }

    Ok(FitResult {
        theta: result_theta,
        se: result_se,
        games: games_seen,
        ranking,
        top_gap,
        decision,
        next_pair,
        rep_cap_reached,
    })
}

/// bt.py's stdout table, byte for byte.
pub fn render_table(res: &FitResult) -> String {
    let mut s = format!("{:<5}{:<20}{:>9}{:>8}   95% CI\n", "rank", "label", "theta", "se");
    for row in &res.ranking {
        s += &format!(
            "{:<5}{:<20}{:>9.3}{:>8.3}   [{:.2}, {:.2}]\n",
            row.rank,
            row.label,
            res.theta[&row.label],
            res.se[&row.label],
            row.ci[0],
            row.ci[1]
        );
    }
    if let Some(g) = &res.top_gap {
        s += &format!("top gap: {:.3} (z={}, SE {})\n", g.gap, g.z, g.se_gap);
    }
    s += &format!("decision: {}", res.decision);
    if let Some(np) = &res.next_pair {
        s += &format!("  (next: judge {} vs {})", np[0], np[1]);
    }
    s += "\n";
    s
}