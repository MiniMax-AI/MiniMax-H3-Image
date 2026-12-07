//! Parity against the reference Python: the fixtures in `fixtures/` were
//! produced by the skill's plan.py / bt.py (see fixtures/make_fixtures.py),
//! and the Rust engine must reproduce them — schedules, keys, thetas, SEs,
//! rankings, decisions, and the stdout table.

use knockout::fit::{self, FitOptions};
use knockout::ledger::load_key;
use knockout::plan::{build_schedule, Mode};
use knockout::types::Entries;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(name)
}

fn read_json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap())
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn read_jsonl(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

const SCENARIOS: [&str; 3] = ["continue", "win", "tie"];

#[test]
fn plan_parity_round_robin_schedule_and_key() {
    for scenario in SCENARIOS {
        let dir = fixture(scenario);
        let entries: Entries = serde_json::from_value(read_json(&dir.join("entries.json")))
            .unwrap();
        let (schedule, key) = build_schedule(&entries, Mode::RoundRobin, 0.1, 0, None).unwrap();

        let expected: Vec<Value> = read_jsonl(&dir.join("schedule.jsonl"));
        let mine: Vec<Value> = schedule
            .iter()
            .map(|g| serde_json::to_value(g).unwrap())
            .collect();
        assert_eq!(mine, expected, "schedule, scenario {scenario}");

        let expected_key = read_json(&dir.join("key.json"));
        let mine_key = serde_json::to_value(&key).unwrap();
        assert_eq!(mine_key, expected_key, "key, scenario {scenario}");
    }
}

#[test]
fn fit_parity_theta_se_ranking_decision() {
    for scenario in SCENARIOS {
        let dir = fixture(scenario);
        let votes = fit::load_votes(&dir.join("votes.jsonl")).unwrap();
        let key = load_key(Some(&dir.join("key.json"))).unwrap();
        let res = fit::run(&votes, key.as_ref(), &FitOptions::default()).unwrap();

        let expected = read_json(&dir.join("bt_output.json"));
        let mine = serde_json::to_value(&res).unwrap();
        assert_eq!(mine, expected, "fit output, scenario {scenario}");

        let expected_theta = read_json(&dir.join("theta.json"));
        let mine_theta = serde_json::to_value(&res.theta).unwrap();
        assert_eq!(mine_theta, expected_theta, "strengths, scenario {scenario}");
    }
}

#[test]
fn fit_parity_stdout_table() {
    for scenario in SCENARIOS {
        let dir = fixture(scenario);
        let votes = fit::load_votes(&dir.join("votes.jsonl")).unwrap();
        let key = load_key(Some(&dir.join("key.json"))).unwrap();
        let res = fit::run(&votes, key.as_ref(), &FitOptions::default()).unwrap();
        let table = fit::render_table(&res);
        let expected = std::fs::read_to_string(dir.join("bt_stdout.txt")).unwrap();
        assert_eq!(
            table.replace("\r\n", "\n"),
            expected.replace("\r\n", "\n"),
            "table, scenario {scenario}"
        );
    }
}

#[test]
fn plan_parity_greedy_eps_zero_is_murkiest_first() {
    let dir = fixture("continue");
    let entries: Entries = serde_json::from_value(read_json(&dir.join("entries.json")))
        .unwrap();
    let theta: BTreeMap<String, f64> =
        serde_json::from_value(read_json(&dir.join("theta.json"))).unwrap();
    // eps 0 never consults the rng, so the schedule must match plan.py's
    let (schedule, key) =
        build_schedule(&entries, Mode::Greedy, 0.0, 0, Some(&theta)).unwrap();
    let expected: Vec<Value> = read_jsonl(&dir.join("g_schedule.jsonl"));
    let mine: Vec<Value> = schedule
        .iter()
        .map(|g| serde_json::to_value(g).unwrap())
        .collect();
    assert_eq!(mine, expected, "greedy eps=0 schedule");
    let expected_key = read_json(&dir.join("g_key.json"));
    assert_eq!(serde_json::to_value(&key).unwrap(), expected_key);
}

#[test]
fn plan_greedy_eps_escape_covers_every_pair_deterministically() {
    let dir = fixture("continue");
    let entries: Entries = serde_json::from_value(read_json(&dir.join("entries.json")))
        .unwrap();
    let theta: BTreeMap<String, f64> =
        serde_json::from_value(read_json(&dir.join("theta.json"))).unwrap();

    // ε-escapes use the Rust rng (not Python's MT), so the order may differ
    // from plan.py's — the pair multiset and determinism are the contract.
    let (a, _) = build_schedule(&entries, Mode::Greedy, 0.1, 0, Some(&theta)).unwrap();
    let (b, _) = build_schedule(&entries, Mode::Greedy, 0.1, 0, Some(&theta)).unwrap();
    assert_eq!(a, b, "same seed, same schedule");

    let unordered = |games: &[knockout::types::ScheduleGame]| -> Vec<[String; 2]> {
        let mut v: Vec<[String; 2]> = games
            .iter()
            .map(|g| {
                let mut p = [g.left.label.clone(), g.right.label.clone()];
                p.sort();
                p
            })
            .collect();
        v.sort();
        v
    };
    assert_eq!(unordered(&a), unordered(&b));
    let expected = unordered(
        &read_jsonl(&dir.join("greedy_schedule.jsonl"))
            .iter()
            .map(|v| serde_json::from_value::<knockout::types::ScheduleGame>(v.clone()).unwrap())
            .collect::<Vec<_>>(),
    );
    assert_eq!(unordered(&a), expected, "every pair exactly once");
}