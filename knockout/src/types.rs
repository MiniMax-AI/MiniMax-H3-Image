use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The knockout input: one entry per candidate.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Entries {
    pub candidates: Vec<Candidate>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Candidate {
    pub label: String,
    pub images: Vec<String>,
}

/// One side of a scheduled game. `id` is the blind label (X{i}/Y{i});
/// `label` is the candidate it hides — sealed into key.json, never shown.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Side {
    pub id: String,
    pub label: String,
    pub images: Vec<String>,
}

/// One game in schedule.jsonl (plan.py format).
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct ScheduleGame {
    pub game: usize,
    pub left: Side,
    pub right: Side,
    /// Orders to judge, in order. plan.py emits ["XY", "YX"].
    pub orders: Vec<String>,
}

impl ScheduleGame {
    /// (left_id, right_id) for one display order: "XY" puts X left, "YX" puts Y left.
    pub fn sides(&self, order: &str) -> Result<(&str, &str), String> {
        let (a, b) = (self.left.id.as_str(), self.right.id.as_str());
        match order {
            "XY" => Ok((a, b)),
            "YX" => Ok((b, a)),
            other => Err(format!(
                "game {}: unknown order {other:?} (expected XY or YX)",
                self.game
            )),
        }
    }
}

/// The sealed key: blind id -> candidate label.
pub type Key = BTreeMap<String, String>;

/// One order's verdict, one line of orders.jsonl.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct OrderVote {
    pub game: usize,
    pub order: String,
    /// Blind id of the winning side, or "TIE".
    pub winner: String,
    pub x: String,
    pub y: String,
}

/// One confirmed game, one line of votes.jsonl (bt.py format).
/// `orders` is audit extra: per-order winners as judged.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct ConfirmedVote {
    pub game: usize,
    pub a: String,
    pub b: String,
    /// Blind id of the swap-confirmed winner, or "TIE".
    pub winner: String,
    #[serde(default = "default_true")]
    pub confirmed: bool,
    #[serde(default)]
    pub orders: BTreeMap<String, String>,
}

fn default_true() -> bool {
    true
}