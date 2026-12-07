//! Stop rules, guards, and unseal — driven through the public fit API on
//! synthetic votes (the fixture scenarios cover WIN / TIE / CONTINUE end to
//! end; these pin the branches and the error boundaries).

use knockout::fit::{self, FitError, FitOptions};
use knockout::types::{ConfirmedVote, Key};
use std::collections::BTreeMap;

fn cv(game: usize, a: &str, b: &str, winner: &str) -> ConfirmedVote {
    ConfirmedVote {
        game,
        a: a.to_string(),
        b: b.to_string(),
        winner: winner.to_string(),
        confirmed: true,
        orders: BTreeMap::new(),
    }
}

fn key(pairs: &[(&str, &str, &str, &str)]) -> Key {
    // (game, a, b, winner) -> blind key X{g}/Y{g}
    let mut k = Key::new();
    for (g, a, b, _) in pairs {
        k.insert(format!("X{g}"), a.to_string());
        k.insert(format!("Y{g}"), b.to_string());
    }
    k
}

#[test]
fn min_reps_defers_every_decision() {
    // alpha in 2 games, beta/gamma in 1 -> under min-reps (2): CONTINUE with
    // the under-replicated pair as next, whatever the thetas say.
    let votes = vec![
        cv(0, "alpha", "beta", "alpha"),
        cv(1, "alpha", "gamma", "alpha"),
    ];
    let res = fit::run(&votes, None, &FitOptions::default()).unwrap();
    assert_eq!(res.decision, "CONTINUE");
    let mut np = res.next_pair.expect("next pair while under-replicated");
    np.sort();
    assert_eq!(np, ["beta", "gamma"]);
    assert!(res.top_gap.is_none(), "no gap verdict before min-reps");
}

#[test]
fn phantom_vote_errors_instead_of_spawning_arms() {
    let k = key(&[("0", "alpha", "beta", "alpha")]);
    let votes = vec![
        cv(0, "X0", "Y0", "X0"),
        cv(1, "X9", "Y9", "X9"), // stale schedule: not in the key
    ];
    let err = fit::run(&votes, Some(&k), &FitOptions::default()).unwrap_err();
    match &err {
        FitError::Phantom { game, a, b } => {
            assert_eq!((*game, a.as_str(), b.as_str()), (1, "X9", "Y9"));
        }
        other => panic!("expected Phantom, got {other}"),
    }
    // bt.py's message shape
    assert!(
        err.to_string()
            .contains("blind ids 'X9'/'Y9' not in key — game not in the schedule?"),
        "{err}"
    );
}

#[test]
fn winner_outside_the_pair_errors() {
    let k = key(&[("0", "alpha", "beta", "alpha")]);
    let votes = vec![cv(0, "X0", "Y0", "X9")];
    let err = fit::run(&votes, Some(&k), &FitOptions::default()).unwrap_err();
    match &err {
        FitError::WinnerNotInPair { game, winner, a, b } => {
            assert_eq!((*game, winner.as_str(), a.as_str(), b.as_str()), (0, "X9", "alpha", "beta"));
        }
        other => panic!("expected WinnerNotInPair, got {other}"),
    }
    assert!(err.to_string().contains("winner 'X9' not in pair"), "{err}");
}

#[test]
fn no_confirmed_votes_errors() {
    let err = fit::run(&[], None, &FitOptions::default()).unwrap_err();
    assert!(matches!(err, FitError::NoVotes));
    assert_eq!(err.to_string(), "no confirmed votes");
    // unconfirmed lines are skipped, leaving nothing
    let mut v = cv(0, "alpha", "beta", "alpha");
    v.confirmed = false;
    let err = fit::run(&[v], None, &FitOptions::default()).unwrap_err();
    assert!(matches!(err, FitError::NoVotes));
}

#[test]
fn unseal_maps_blind_ids_to_candidates() {
    let k = key(&[("0", "alpha", "beta", "alpha"), ("1", "alpha", "gamma", "alpha")]);
    let votes = vec![cv(0, "X0", "Y0", "X0"), cv(1, "X1", "Y1", "X1")];
    let res = fit::run(&votes, Some(&k), &FitOptions::default()).unwrap();
    // games/theta speak candidate, not blind ids
    assert!(res.games.contains_key("alpha") && res.games.contains_key("beta"));
    assert!(!res.games.contains_key("X0"));
    // keyless fit keeps the blind ids as labels
    let res2 = fit::run(&votes, None, &FitOptions::default()).unwrap();
    assert!(res2.games.contains_key("X0") && res2.games.contains_key("Y0"));
}

#[test]
fn load_votes_last_line_per_game_wins() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("votes.jsonl");
    // game 0 re-recorded: X first, then Y — the ledger's last line wins
    std::fs::write(
        &path,
        concat!(
            "{\"game\":0,\"a\":\"A\",\"b\":\"B\",\"winner\":\"A\",\"confirmed\":true}\n",
            "{\"game\":0,\"a\":\"A\",\"b\":\"B\",\"winner\":\"B\",\"confirmed\":true}\n",
            "\n",
            "{\"game\":1,\"a\":\"B\",\"b\":\"C\",\"winner\":\"B\",\"confirmed\":true}\n",
        ),
    )
    .unwrap();
    let votes = fit::load_votes(&path).unwrap();
    assert_eq!(votes.len(), 2);
    let res = fit::run(&votes, None, &FitOptions::default()).unwrap();
    // B won its last-recorded game against A and beat C outright
    assert_eq!(res.ranking[0].label, "B");
}

/// Cyclic votes A>B, B>C, C>A: every arm 1-1, thetas collapse, the gap never
/// opens — the state the rep cap exists to end.
fn cyclic_votes(per_pair: usize) -> Vec<ConfirmedVote> {
    let mut votes = Vec::new();
    let mut game = 0;
    for _ in 0..per_pair {
        votes.push(cv(game, "A", "B", "A"));
        votes.push(cv(game + 1, "B", "C", "B"));
        votes.push(cv(game + 2, "C", "A", "C"));
        game += 3;
    }
    votes
}

#[test]
fn rep_cap_ends_a_never_ending_knockout() {
    let votes = cyclic_votes(20); // 60 games, 40 per arm
    // no cap: bt.py parity — CONTINUE forever
    let res = fit::run(&votes, None, &FitOptions::default()).unwrap();
    assert_eq!(res.decision, "CONTINUE");
    assert!(!res.rep_cap_reached);
    assert!(res.next_pair.is_some());
    // cap 30 (< 40 games/arm): the leader wins, flagged
    let opts = FitOptions {
        rep_cap: 30,
        ..FitOptions::default()
    };
    let res = fit::run(&votes, None, &opts).unwrap();
    assert!(res.decision.starts_with("WIN "), "{}", res.decision);
    assert!(res.rep_cap_reached);
    // cap above the games played: still CONTINUE
    let opts = FitOptions {
        rep_cap: 50,
        ..FitOptions::default()
    };
    let res = fit::run(&votes, None, &opts).unwrap();
    assert_eq!(res.decision, "CONTINUE");
}