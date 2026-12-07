use crate::rng::Rng;
use crate::types::{Candidate, Entries, Key, ScheduleGame, Side};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Mode {
    RoundRobin,
    Greedy,
}

/// Every pair of labels, in `labels` order (itertools.combinations order).
fn combinations(labels: &[String]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for i in 0..labels.len() {
        for j in i + 1..labels.len() {
            out.push((labels[i].clone(), labels[j].clone()));
        }
    }
    out
}

fn images_of<'a>(cands: &'a [Candidate], label: &str) -> &'a [String] {
    cands
        .iter()
        .find(|c| c.label == label)
        .map(|c| c.images.as_slice())
        .unwrap_or(&[])
}

/// Build the blind schedule. Round-robin: every pair once, X/Y alternating
/// per game. Greedy: pairs ordered murkiest-first by |θ gap| from a previous
/// fit, with an ε escape hatch (plan.py's algorithm, same semantics).
pub fn build_schedule(
    entries: &Entries,
    mode: Mode,
    eps: f64,
    seed: i64,
    strengths: Option<&BTreeMap<String, f64>>,
) -> Result<(Vec<ScheduleGame>, Key), String> {
    let labels: Vec<String> = entries.candidates.iter().map(|c| c.label.clone()).collect();
    if labels.len() < 2 {
        return Err("need >= 2 candidates".into());
    }

    let pair_order: Vec<(String, String)> = if mode == Mode::Greedy {
        let theta = strengths.ok_or("greedy mode needs --strengths (from a fit)")?;
        let gap = |p: &(String, String)| {
            (theta.get(&p.0).copied().unwrap_or(0.0) - theta.get(&p.1).copied().unwrap_or(0.0))
                .abs()
        };
        let mut pairs = combinations(&labels);
        let mut ordered: Vec<(String, String)> = Vec::new();
        let mut rng = Rng::new(seed as u64);
        while !pairs.is_empty() {
            // murkiest first; stable sort keeps combinations order on ties
            pairs.sort_by(|a, b| gap(a).partial_cmp(&gap(b)).unwrap());
            let pick = if rng.random() >= eps {
                pairs[0].clone()
            } else {
                pairs[rng.index(pairs.len())].clone()
            };
            if let Some(pos) = pairs.iter().position(|p| *p == pick) {
                pairs.remove(pos);
            }
            ordered.push(pick);
        }
        ordered
    } else {
        combinations(&labels)
    };

    let mut schedule = Vec::new();
    let mut key = Key::new();
    for (i, (a, b)) in pair_order.iter().enumerate() {
        // alternate which candidate is shown as X
        let (x, y) = if i % 2 == 0 { (a, b) } else { (b, a) };
        let (x_id, y_id) = (format!("X{i}"), format!("Y{i}"));
        key.insert(x_id.clone(), x.clone());
        key.insert(y_id.clone(), y.clone());
        schedule.push(ScheduleGame {
            game: i,
            left: Side {
                id: x_id.clone(),
                label: x.clone(),
                images: images_of(&entries.candidates, x).to_vec(),
            },
            right: Side {
                id: y_id.clone(),
                label: y.clone(),
                images: images_of(&entries.candidates, y).to_vec(),
            },
            orders: vec!["XY".to_string(), "YX".to_string()],
        });
    }
    Ok((schedule, key))
}

/// Write schedule.jsonl + the sealed key.json (plan.py's output pair).
pub fn write_outputs(
    schedule: &[ScheduleGame],
    key: &Key,
    schedule_path: &Path,
    key_path: &Path,
) -> Result<(), String> {
    crate::write_jsonl(schedule_path, schedule)?;
    crate::write_json(key_path, &serde_json::to_value(key).unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries3() -> Entries {
        serde_json::from_value(serde_json::json!({"candidates": [
            {"label": "alpha", "images": ["a.png"]},
            {"label": "beta", "images": ["b.png"]},
            {"label": "gamma", "images": ["c.png"]}
        ]}))
        .unwrap()
    }

    #[test]
    fn round_robin_every_pair_once_blind_and_alternating() {
        let (schedule, key) = build_schedule(&entries3(), Mode::RoundRobin, 0.1, 0, None).unwrap();
        assert_eq!(schedule.len(), 3);
        // game 0: X=alpha Y=beta; game 1 swaps (gamma left); game 2: X=beta
        let g = |i| schedule.iter().find(|g| g.game == i).unwrap();
        assert_eq!(g(0).left.label, "alpha");
        assert_eq!(g(0).right.label, "beta");
        assert_eq!(g(1).left.label, "gamma");
        assert_eq!(g(1).right.label, "alpha");
        assert_eq!(g(2).left.label, "beta");
        assert_eq!(g(2).right.label, "gamma");
        // blind ids line up with the key
        assert_eq!(key["X0"], "alpha");
        assert_eq!(key["Y0"], "beta");
        assert_eq!(key["X1"], "gamma");
        assert_eq!(key["Y2"], "gamma");
        // every game carries both orders
        assert!(schedule.iter().all(|g| g.orders == ["XY", "YX"]));
        // images follow their side
        assert_eq!(g(0).left.images, ["a.png"]);
        assert_eq!(g(1).right.images, ["a.png"]);
    }

    #[test]
    fn four_candidates_six_games() {
        let e: Entries = serde_json::from_value(serde_json::json!({"candidates": [
            {"label": "a", "images": []}, {"label": "b", "images": []},
            {"label": "c", "images": []}, {"label": "d", "images": []}
        ]}))
        .unwrap();
        let (schedule, key) = build_schedule(&e, Mode::RoundRobin, 0.1, 0, None).unwrap();
        assert_eq!(schedule.len(), 6);
        assert_eq!(key.len(), 12);
    }

    #[test]
    fn one_candidate_errors() {
        let e: Entries = serde_json::from_value(serde_json::json!({"candidates": [
            {"label": "solo", "images": []}
        ]}))
        .unwrap();
        let err = build_schedule(&e, Mode::RoundRobin, 0.1, 0, None).unwrap_err();
        assert_eq!(err, "need >= 2 candidates");
    }

    #[test]
    fn greedy_eps_zero_is_murkiest_first_deterministic() {
        let theta: BTreeMap<String, f64> = [
            ("alpha".to_string(), 1.0),
            ("beta".to_string(), 0.95),
            ("gamma".to_string(), -2.0),
        ]
        .into_iter()
        .collect();
        let a = build_schedule(&entries3(), Mode::Greedy, 0.0, 0, Some(&theta)).unwrap();
        let b = build_schedule(&entries3(), Mode::Greedy, 0.0, 999, Some(&theta)).unwrap();
        assert_eq!(a, b, "eps 0 must not consult the rng");
        // murkiest pair first: alpha-beta (gap 0.05)
        assert_eq!(a.0[0].left.label, "alpha");
        assert_eq!(a.0[0].right.label, "beta");
        assert_eq!(a.0.len(), 3);
    }

    #[test]
    fn greedy_needs_strengths() {
        let err = build_schedule(&entries3(), Mode::Greedy, 0.1, 0, None).unwrap_err();
        assert_eq!(err, "greedy mode needs --strengths (from a fit)");
    }

    #[test]
    fn greedy_eps_one_covers_every_pair() {
        let theta: BTreeMap<String, f64> = [("alpha".into(), 0.0), ("beta".into(), 0.0), ("gamma".into(), 0.0)]
            .into_iter()
            .collect();
        let (schedule, _) = build_schedule(&entries3(), Mode::Greedy, 1.0, 3, Some(&theta)).unwrap();
        let mut pairs: Vec<[String; 2]> = schedule
            .iter()
            .map(|g| {
                let mut p = [g.left.label.clone(), g.right.label.clone()];
                p.sort(); // odd games swap X/Y; compare unordered pairs
                p
            })
            .collect();
        pairs.sort();
        assert_eq!(pairs, [["alpha", "beta"], ["alpha", "gamma"], ["beta", "gamma"]]);
    }
}