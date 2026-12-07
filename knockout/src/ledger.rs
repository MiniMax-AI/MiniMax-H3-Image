use crate::types::{ConfirmedVote, Key, OrderVote, ScheduleGame};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The duel state: schedule + the two append-only ledgers.
///
/// orders.jsonl holds one line per order verdict; votes.jsonl holds the
/// swap-confirmed games (bt.py format). Both are append-only and crash-safe:
/// a line for a (game, order) that appears twice resolves last-line-wins, and
/// `load` heals a confirmed line that a crash left missing or stale.
#[derive(Debug)]
pub struct Ledger {
    pub schedule: Vec<ScheduleGame>,
    /// game -> order -> vote (last line wins)
    pub orders: BTreeMap<usize, BTreeMap<String, OrderVote>>,
    /// game -> confirmed line (last line wins)
    pub confirmed: BTreeMap<usize, ConfirmedVote>,
    orders_path: PathBuf,
    votes_path: PathBuf,
}

pub struct NextView<'a> {
    pub game: &'a ScheduleGame,
    pub next_order: String,
    /// order -> winner blind id (or "TIE") for orders already judged
    pub recorded: BTreeMap<String, String>,
}

pub struct GameProgress {
    pub game: usize,
    pub recorded: BTreeMap<String, String>,
    pub confirmed: Option<String>,
}

pub struct StatusView {
    pub games: usize,
    pub judged: usize,
    pub confirmed: usize,
    pub complete: bool,
    pub next: Option<(usize, String)>,
    pub progress: Vec<GameProgress>,
}

pub struct VoteOut {
    pub game: usize,
    pub order: String,
    pub winner: String,
    pub recorded: BTreeMap<String, String>,
    /// the swap-confirmed winner once both orders are in, else null
    pub confirmed: Option<String>,
}

/// The swap-confirmed winner (blind id or "TIE") for a game, in image space:
/// the same side winning in both orders confirms; any disagreement is a TIE.
/// None while any scheduled order still lacks a vote.
fn confirm(game: &ScheduleGame, orders: &BTreeMap<String, OrderVote>) -> Option<String> {
    let mut side: Option<String> = None;
    let mut seen = false;
    for order in &game.orders {
        let v = orders.get(order)?;
        let (lid, rid) = game.sides(order).ok()?;
        let won: Option<String> = match v.winner.as_str() {
            "TIE" => None,
            w if w == lid => Some(lid.to_string()),
            w if w == rid => Some(rid.to_string()),
            _ => return None, // corrupt line; vote-time validation should have caught it
        };
        if !seen {
            side = won;
            seen = true;
        } else if side != won {
            return Some("TIE".to_string());
        }
    }
    seen.then(|| side.unwrap_or_else(|| "TIE".to_string()))
}

fn order_map(orders: &BTreeMap<String, OrderVote>) -> BTreeMap<String, String> {
    orders
        .iter()
        .map(|(o, v)| (o.clone(), v.winner.clone()))
        .collect()
}

impl Ledger {
    pub fn load(schedule_path: &Path, orders_path: &Path, votes_path: &Path) -> Result<Ledger, String> {
        let schedule = crate::read_jsonl::<ScheduleGame>(schedule_path, "schedule")?;
        if !schedule_path.exists() {
            return Err(format!(
                "no schedule at {} — run `knockout plan` first",
                schedule_path.display()
            ));
        }
        let mut orders: BTreeMap<usize, BTreeMap<String, OrderVote>> = BTreeMap::new();
        for v in crate::read_jsonl::<OrderVote>(orders_path, "orders")? {
            let game = schedule
                .iter()
                .find(|g| g.game == v.game)
                .ok_or_else(|| format!("order line: game {} not in the schedule", v.game))?;
            if v.order != "XY" && v.order != "YX" {
                return Err(format!(
                    "order line: game {} bad order {:?}",
                    v.game, v.order
                ));
            }
            if v.x != game.left.id || v.y != game.right.id {
                return Err(format!(
                    "order line: game {} x/y {:?}/{:?} do not match the schedule {:?}/{:?}",
                    v.game, v.x, v.y, game.left.id, game.right.id
                ));
            }
            if v.winner != "TIE" && v.winner != game.left.id && v.winner != game.right.id {
                return Err(format!(
                    "order line: game {} winner {:?} not in pair",
                    v.game, v.winner
                ));
            }
            orders.entry(v.game).or_default().insert(v.order.clone(), v);
        }
        let mut confirmed: BTreeMap<usize, ConfirmedVote> = BTreeMap::new();
        for v in crate::read_jsonl::<ConfirmedVote>(votes_path, "votes")? {
            confirmed.insert(v.game, v);
        }
        let mut led = Ledger {
            schedule,
            orders,
            confirmed,
            orders_path: orders_path.to_path_buf(),
            votes_path: votes_path.to_path_buf(),
        };
        let healed = led.heal()?;
        if healed > 0 {
            eprintln!("knockout: healed {healed} confirmed game(s) missing from votes.jsonl");
        }
        Ok(led)
    }

    /// Append confirmed lines that both-orders-in games are missing (or stale).
    /// Idempotent: once healed, nothing more to append.
    fn heal(&mut self) -> Result<usize, String> {
        let mut healed = 0;
        for g in &self.schedule {
            let Some(orders) = self.orders.get(&g.game) else {
                continue;
            };
            if !g.orders.iter().all(|o| orders.contains_key(o)) {
                continue;
            }
            let expected = confirm(g, orders);
            let current = order_map(orders);
            let stale = match &expected {
                Some(w) => self.confirmed.get(&g.game).map_or(true, |c| {
                    c.winner != *w || c.orders != current
                }),
                None => true,
            };
            if stale {
                let line = ConfirmedVote {
                    game: g.game,
                    a: g.left.id.clone(),
                    b: g.right.id.clone(),
                    winner: expected.unwrap_or_else(|| "TIE".to_string()),
                    confirmed: true,
                    orders: current,
                };
                crate::append_jsonl(&self.votes_path, &json!(line))?;
                self.confirmed.insert(g.game, line);
                healed += 1;
            }
        }
        Ok(healed)
    }

    /// The first game with an order still unjudged, in schedule order.
    pub fn next(&self) -> Option<NextView<'_>> {
        for g in &self.schedule {
            let recorded = self.orders.get(&g.game);
            if let Some(next_order) = g
                .orders
                .iter()
                .find(|o| recorded.map_or(true, |r| !r.contains_key(*o)))
            {
                return Some(NextView {
                    game: g,
                    next_order: next_order.clone(),
                    recorded: recorded.map(order_map).unwrap_or_default(),
                });
            }
        }
        None
    }

    /// Record one order's verdict. Winner: a blind id ("X0"/"Y0"), a bare
    /// "X"/"Y" resolved against the game, or "TIE". Order: given, or the
    /// first unrecorded one (an already-recorded order may be re-recorded
    /// with --order; the last line wins everywhere).
    pub fn vote(
        &mut self,
        game_idx: usize,
        winner_raw: &str,
        order: Option<&str>,
    ) -> Result<VoteOut, String> {
        let g = self
            .schedule
            .iter()
            .find(|g| g.game == game_idx)
            .ok_or_else(|| format!("game {game_idx} not in the schedule"))?;
        let winner = match winner_raw {
            "TIE" => "TIE".to_string(),
            "X" => g.left.id.clone(),
            "Y" => g.right.id.clone(),
            w if w == g.left.id || w == g.right.id => w.to_string(),
            other => {
                return Err(format!(
                    "vote: winner {other:?} not in pair ({:?}/{:?}) — expected a blind id, X, Y, or TIE",
                    g.left.id, g.right.id
                ))
            }
        };
        let recorded = self.orders.entry(game_idx).or_default();
        let order = match order {
            Some(o) => {
                if !g.orders.iter().any(|s| s == o) {
                    return Err(format!(
                        "game {game_idx} has no order {o:?} (expected {:?})",
                        g.orders
                    ));
                }
                o.to_string()
            }
            None => g
                .orders
                .iter()
                .find(|o| !recorded.contains_key(*o))
                .cloned()
                .ok_or_else(|| {
                    format!("game {game_idx}: both orders already recorded — pass --order to re-record one")
                })?,
        };
        let line = OrderVote {
            game: game_idx,
            order: order.clone(),
            winner: winner.clone(),
            x: g.left.id.clone(),
            y: g.right.id.clone(),
        };
        crate::append_jsonl(&self.orders_path, &json!(line))?;
        recorded.insert(order.clone(), line);

        let confirmed = confirm(g, recorded);
        let mut confirmed_out = None;
        if let Some(w) = confirmed {
            let cv = ConfirmedVote {
                game: game_idx,
                a: g.left.id.clone(),
                b: g.right.id.clone(),
                winner: w.clone(),
                confirmed: true,
                orders: order_map(recorded),
            };
            crate::append_jsonl(&self.votes_path, &json!(cv))?;
            self.confirmed.insert(game_idx, cv);
            confirmed_out = Some(w);
        }
        Ok(VoteOut {
            game: game_idx,
            order,
            winner,
            recorded: order_map(recorded),
            confirmed: confirmed_out,
        })
    }

    pub fn status(&self) -> StatusView {
        let mut progress = Vec::new();
        let (mut judged, mut confirmed) = (0, 0);
        for g in &self.schedule {
            let recorded = order_map(self.orders.get(&g.game).unwrap_or(&Default::default()));
            if !recorded.is_empty() {
                judged += 1;
            }
            let c = self.confirmed.get(&g.game).filter(|c| c.confirmed).map(|c| c.winner.clone());
            if c.is_some() {
                confirmed += 1;
            }
            progress.push(GameProgress {
                game: g.game,
                recorded,
                confirmed: c,
            });
        }
        let next = self.next().map(|n| (n.game.game, n.next_order));
        StatusView {
            games: self.schedule.len(),
            judged,
            confirmed,
            complete: next.is_none() && confirmed == self.schedule.len(),
            next,
            progress,
        }
    }
}

/// The sealed key, for `fit`'s unseal.
pub fn load_key(path: Option<&Path>) -> Result<Option<Key>, String> {
    match path {
        None => Ok(None),
        Some(p) => {
            let text = std::fs::read_to_string(p)
                .map_err(|e| format!("key {}: {e}", p.display()))?;
            let key: Key =
                serde_json::from_str(&text).map_err(|e| format!("key {}: {e}", p.display()))?;
            Ok(Some(key))
        }
    }
}

/// JSON views (the CLI's output contract — blind: ids and images only).
pub fn next_json(v: &NextView) -> Value {
    let g = v.game;
    let (lid, rid) = g.sides(&v.next_order).unwrap();
    let side = |id: &str| {
        if id == g.left.id {
            json!({"id": g.left.id, "images": g.left.images})
        } else {
            json!({"id": g.right.id, "images": g.right.images})
        }
    };
    let orders = g
        .orders
        .iter()
        .map(|o| {
            let (l, r) = g.sides(o).unwrap();
            (o.clone(), json!({"left": l, "right": r}))
        })
        .collect::<serde_json::Map<_, _>>();
    json!({
        "game": g.game,
        "x": {"id": g.left.id, "images": g.left.images},
        "y": {"id": g.right.id, "images": g.right.images},
        "orders": orders,
        "recorded": v.recorded,
        "next_order": v.next_order,
        "show": {"left": side(lid), "right": side(rid)},
    })
}

pub fn status_json(s: &StatusView, schedule_path: &Path) -> Value {
    json!({
        "schedule": schedule_path.display().to_string(),
        "games": s.games,
        "judged": s.judged,
        "confirmed": s.confirmed,
        "complete": s.complete,
        "next": s.next.as_ref().map(|(g, o)| json!({"game": g, "next_order": o})),
        "progress": s.progress.iter().map(|p| json!({
            "game": p.game,
            "recorded": p.recorded,
            "confirmed": p.confirmed,
        })).collect::<Vec<_>>(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{build_schedule, Mode};
    use crate::types::Entries;
    use std::fs;

    struct Kit {
        dir: tempfile::TempDir,
    }
    impl Kit {
        fn new(n_cands: usize) -> Kit {
            let dir = tempfile::tempdir().unwrap();
            let cands: Vec<serde_json::Value> = (0..n_cands)
                .map(|i| json!({"label": format!("c{i}"), "images": [format!("{i}.png")]}))
                .collect();
            let entries: Entries = serde_json::from_value(json!({"candidates": cands})).unwrap();
            let (schedule, key) = build_schedule(&entries, Mode::RoundRobin, 0.1, 0, None).unwrap();
            crate::plan::write_outputs(
                &schedule,
                &key,
                &dir.path().join("schedule.jsonl"),
                &dir.path().join("key.json"),
            )
            .unwrap();
            Kit { dir }
        }
        fn schedule(&self) -> PathBuf {
            self.dir.path().join("schedule.jsonl")
        }
        fn orders(&self) -> PathBuf {
            self.dir.path().join("orders.jsonl")
        }
        fn votes(&self) -> PathBuf {
            self.dir.path().join("votes.jsonl")
        }
        fn load(&self) -> Ledger {
            Ledger::load(&self.schedule(), &self.orders(), &self.votes()).unwrap()
        }
        fn vote(&self, game: usize, winner: &str, order: Option<&str>) -> Result<VoteOut, String> {
            let mut led = self.load();
            let out = led.vote(game, winner, order)?;
            // persist nothing extra: vote() appends itself
            Ok(out)
        }
    }

    #[test]
    fn next_walks_games_in_order_and_resumes_mid_game() {
        let kit = Kit::new(3);
        let led = kit.load();
        let n = led.next().unwrap();
        assert_eq!(n.game.game, 0);
        assert_eq!(n.next_order, "XY");

        // first order of game 0 judged -> next is still game 0, other order
        kit.vote(0, "X0", None).unwrap();
        let led = kit.load();
        let n = led.next().unwrap();
        assert_eq!(n.game.game, 0, "incomplete game resumes first");
        assert_eq!(n.next_order, "YX");

        // both orders -> game 1
        kit.vote(0, "X0", None).unwrap();
        let led = kit.load();
        assert_eq!(led.next().unwrap().game.game, 1);

        // run game 1 out, then game 2 -> all done
        kit.vote(1, "X1", None).unwrap();
        kit.vote(1, "X1", None).unwrap();
        kit.vote(2, "X2", None).unwrap();
        kit.vote(2, "X2", None).unwrap();
        let led = kit.load();
        assert!(led.next().is_none());
        let s = led.status();
        assert!(s.complete);
        assert_eq!((s.games, s.judged, s.confirmed), (3, 3, 3));
    }

    #[test]
    fn swap_confirmation_matrix() {
        // (order XY winner, order YX winner) -> confirmed
        let cases = [
            ("X0", "X0", "X0"), // same image (X) wins both orders
            ("Y0", "Y0", "Y0"), // same image (Y) wins both
            ("X0", "Y0", "TIE"), // both-left = position bias
            ("Y0", "X0", "TIE"), // both-right
            ("TIE", "TIE", "TIE"),
            ("TIE", "X0", "TIE"), // one order tied
        ];
        for (i, (w1, w2, want)) in cases.into_iter().enumerate() {
            let kit = Kit::new(3);
            kit.vote(0, w1, Some("XY")).unwrap();
            let out = kit.vote(0, w2, Some("YX")).unwrap();
            assert_eq!(
                out.confirmed.as_deref(),
                Some(want),
                "case {i}: XY={w1} YX={w2}"
            );
            // and the ledger on disk agrees after a reload
            let led = kit.load();
            assert_eq!(led.confirmed[&0].winner, want);
        }
    }

    #[test]
    fn bare_xy_winner_resolves_per_game() {
        let kit = Kit::new(3);
        let out = kit.vote(2, "X", None).unwrap(); // game 2: X2=beta side
        assert_eq!(out.winner, "X2");
        let out = kit.vote(2, "Y", None).unwrap();
        assert_eq!(out.winner, "Y2");
    }

    #[test]
    fn vote_rejects_unknown_game_and_bogus_winner() {
        let kit = Kit::new(3);
        let mut led = kit.load();
        assert!(led.vote(9, "X", None).is_err());
        let mut led = kit.load();
        assert!(led.vote(0, "X9", None).is_err());
        // bare X/Y and exact ids and TIE are fine
        assert!(led.vote(0, "X0", None).is_ok());
        let mut led = kit.load();
        assert!(led.vote(0, "TIE", None).is_ok());
    }

    #[test]
    fn re_record_needs_explicit_order_and_last_wins() {
        let kit = Kit::new(3);
        kit.vote(0, "X0", Some("XY")).unwrap();
        kit.vote(0, "X0", Some("YX")).unwrap(); // confirmed X0
        // both orders in: default order errors
        let mut led = kit.load();
        assert!(led.vote(0, "Y0", None).is_err());
        // re-record XY with --order: confirmed flips to TIE
        let out = led.vote(0, "Y0", Some("XY")).unwrap();
        assert_eq!(out.confirmed.as_deref(), Some("TIE"));
        drop(led);
        let led = kit.load();
        assert_eq!(led.confirmed[&0].winner, "TIE");
        // orders.jsonl now holds 3 lines; reload is last-line-wins
        let lines = fs::read_to_string(kit.orders()).unwrap();
        assert_eq!(lines.lines().count(), 3);
    }

    #[test]
    fn resume_after_interrupt_heals_missing_confirmation() {
        let kit = Kit::new(3);
        // simulate a crash between the orders append and the confirmed append:
        // orders.jsonl has both orders for game 0, votes.jsonl is empty.
        let o1 = json!({"game": 0, "order": "XY", "winner": "X0", "x": "X0", "y": "Y0"});
        let o2 = json!({"game": 0, "order": "YX", "winner": "X0", "x": "X0", "y": "Y0"});
        fs::write(
            kit.orders(),
            format!("{}\n{}\n", serde_json::to_string(&o1).unwrap(), serde_json::to_string(&o2).unwrap()),
        )
        .unwrap();
        assert!(!kit.votes().exists());

        let led = kit.load();
        // healed on load: game 0 confirmed X0, next is game 1
        assert_eq!(led.confirmed[&0].winner, "X0");
        assert_eq!(led.next().unwrap().game.game, 1);
        // the heal is persisted and idempotent (no second heal line)
        let votes = fs::read_to_string(kit.votes()).unwrap();
        assert_eq!(votes.lines().count(), 1);
        let led2 = kit.load();
        assert_eq!(led2.confirmed.len(), 1);
    }

    #[test]
    fn corrupt_order_line_is_rejected() {
        let kit = Kit::new(3);
        let bad = json!({"game": 0, "order": "XY", "winner": "Z9", "x": "X0", "y": "Y0"});
        fs::write(
            kit.orders(),
            format!("{}\n", serde_json::to_string(&bad).unwrap()),
        )
        .unwrap();
        let err = Ledger::load(&kit.schedule(), &kit.orders(), &kit.votes()).unwrap_err();
        assert!(err.contains("not in pair"), "{err}");
    }

    #[test]
    fn missing_schedule_says_run_plan() {
        let dir = tempfile::tempdir().unwrap();
        let err = Ledger::load(
            &dir.path().join("schedule.jsonl"),
            &dir.path().join("orders.jsonl"),
            &dir.path().join("votes.jsonl"),
        )
        .unwrap_err();
        assert!(err.contains("knockout plan"), "{err}");
    }
}