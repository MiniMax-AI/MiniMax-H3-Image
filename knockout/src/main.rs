use clap::{Parser, Subcommand};
use knockout::fit::{self, FitOptions};
use knockout::ledger::{self, Ledger};
use knockout::plan::{self, Mode};
use knockout::types::Entries;
use serde_json::json;
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(
    name = "knockout",
    version,
    about = "Blind pairwise knockout for visual candidates: order-swapped duels, \
             swap-confirmed votes, Bradley-Terry ranking with sequential stop rules. \
             The agent drives; the owner judges."
)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Build the blind schedule + sealed key from entries.json
    Plan {
        entries: PathBuf,
        #[arg(long, default_value = "schedule.jsonl")]
        out: PathBuf,
        #[arg(long, default_value = "key.json")]
        key: PathBuf,
        #[arg(long, value_enum, default_value = "round-robin")]
        mode: Mode,
        #[arg(long, default_value_t = 0.1)]
        eps: f64,
        #[arg(long, default_value_t = 0)]
        seed: i64,
        /// Fit strengths JSON for --mode greedy
        #[arg(long)]
        strengths: Option<PathBuf>,
    },
    /// Pair-at-a-time duel interface: --next, --vote, --status
    Duel {
        /// Print the next unjudged game (blind labels, image paths, both orders)
        #[arg(long)]
        next: bool,
        /// Record one order's verdict: --vote <GAME> <X|Y|TIE>
        #[arg(long, num_args = 2, value_names = ["GAME", "WINNER"])]
        vote: Option<Vec<String>>,
        /// Which order the verdict is for (default: the first unrecorded one)
        #[arg(long)]
        order: Option<String>,
        /// Games left and resume state
        #[arg(long)]
        status: bool,
        #[arg(long, default_value = "schedule.jsonl")]
        schedule: PathBuf,
        #[arg(long, default_value = "orders.jsonl")]
        orders: PathBuf,
        #[arg(long, default_value = "votes.jsonl")]
        votes: PathBuf,
    },
    /// BT-MLE fit + stop rules: votes + key -> ranking and decision
    Fit {
        votes: PathBuf,
        /// key.json from plan (unseal X/Y; omit to fit blind ids as-is)
        #[arg(long)]
        key: Option<PathBuf>,
        #[arg(long, default_value_t = 2.5)]
        gate: f64,
        #[arg(long, default_value_t = 0.15)]
        se_floor: f64,
        /// Games each candidate must appear in before any decision
        #[arg(long, default_value_t = 2)]
        min_reps: usize,
        /// Backstop: cap games per candidate (0 = off)
        #[arg(long, default_value_t = 0)]
        rep_cap: usize,
        #[arg(long)]
        json: Option<PathBuf>,
        /// Write {label: theta} for plan --mode greedy
        #[arg(long)]
        strengths: Option<PathBuf>,
    },
    /// Matched-frame extraction from videos (same timestamps, PNG)
    Frames {
        videos: Vec<PathBuf>,
        /// Comma-separated timestamps in seconds
        #[arg(long, value_delimiter = ',', required = true)]
        times: Vec<f64>,
        /// ffmpeg crop expression, e.g. iw/2:ih/2:iw/4:ih/4
        #[arg(long)]
        crop: Option<String>,
        #[arg(long, default_value = "frames")]
        out: PathBuf,
        /// Write an entries.json for plan from the extracted frames
        #[arg(long)]
        entries: Option<PathBuf>,
    },
    /// Resize images to a fixed total-pixel budget (Lanczos, never upscale)
    Normalize {
        /// Images and/or entries.json files
        inputs: Vec<PathBuf>,
        #[arg(long, default_value = "normalized")]
        out: PathBuf,
        /// Total-pixel budget (default 768*768)
        #[arg(long, default_value_t = 589_824)]
        budget: u64,
        /// Write an updated entries.json (default: <out>/entries.json when
        /// an entries file was given as input)
        #[arg(long)]
        entries: Option<PathBuf>,
    },
}

fn main() {
    let cli = Cli::parse();
    if let Err(e) = run(cli.cmd) {
        eprintln!("knockout: {e}");
        std::process::exit(1);
    }
}

fn run(cmd: Cmd) -> Result<(), String> {
    match cmd {
        Cmd::Plan {
            entries,
            out,
            key,
            mode,
            eps,
            seed,
            strengths,
        } => {
            let entries: Entries = read_json(&entries)?;
            let strengths = match &strengths {
                Some(p) => Some(read_json::<std::collections::BTreeMap<String, f64>>(p)?),
                None => None,
            };
            let (schedule, sealed) = plan::build_schedule(&entries, mode, eps, seed, strengths.as_ref())?;
            plan::write_outputs(&schedule, &sealed, &out, &key)?;
            println!(
                "{} games -> {}; key sealed in {}",
                schedule.len(),
                out.display(),
                key.display()
            );
            Ok(())
        }
        Cmd::Duel {
            next,
            vote,
            order,
            status,
            schedule,
            orders,
            votes,
        } => {
            let actions = [next, vote.is_some(), status]
                .iter()
                .filter(|b| **b)
                .count();
            if actions != 1 {
                return Err("pass exactly one of --next, --vote <GAME> <WINNER>, --status".into());
            }
            let mut led = Ledger::load(&schedule, &orders, &votes)?;
            if next {
                match led.next() {
                    Some(v) => println!("{}", serde_json::to_string(&ledger::next_json(&v)).unwrap()),
                    None => {
                        let s = led.status();
                        println!(
                            "{}",
                            serde_json::to_string(&json!({
                                "done": true,
                                "games": s.games,
                                "judged": s.judged,
                                "confirmed": s.confirmed,
                            }))
                            .unwrap()
                        );
                    }
                }
            } else if let Some(args) = vote {
                let game: usize = args[0].parse().map_err(|_| {
                    format!("game id {:?} is not a number", args[0])
                })?;
                let out = led.vote(game, &args[1], order.as_deref())?;
                println!(
                    "{}",
                    serde_json::to_string(&json!({
                        "game": out.game,
                        "order": out.order,
                        "winner": out.winner,
                        "recorded": out.recorded,
                        "confirmed": out.confirmed,
                    }))
                    .unwrap()
                );
            } else {
                println!(
                    "{}",
                    serde_json::to_string(&ledger::status_json(&led.status(), &schedule)).unwrap()
                );
            }
            Ok(())
        }
        Cmd::Fit {
            votes,
            key,
            gate,
            se_floor,
            min_reps,
            rep_cap,
            json,
            strengths,
        } => {
            let votes = fit::load_votes(&votes)?;
            let key = ledger::load_key(key.as_deref())?;
            let opts = FitOptions {
                gate,
                se_floor,
                min_reps,
                rep_cap,
            };
            let res = fit::run(&votes, key.as_ref(), &opts).map_err(|e| e.to_string())?;
            print!("{}", fit::render_table(&res));
            if let Some(p) = &json {
                let v = serde_json::to_value(&res).map_err(|e| e.to_string())?;
                knockout::write_json(p, &v)?;
            }
            if let Some(p) = &strengths {
                let v = serde_json::to_value(&res.theta).map_err(|e| e.to_string())?;
                knockout::write_json(p, &v)?;
            }
            Ok(())
        }
        Cmd::Frames {
            videos,
            times,
            crop,
            out,
            entries,
        } => {
            let result =
                knockout::frames::extract_all(&videos, &times, crop.as_deref(), &out, entries.as_deref())?;
            for (i, v) in result.iter().enumerate() {
                println!(
                    "{:02}  {}  ({} frames -> {})",
                    i,
                    v.video.display(),
                    v.frames.len(),
                    out.join(format!("{i:02}")).display()
                );
            }
            if let Some(p) = &entries {
                println!("entries -> {}", p.display());
            }
            Ok(())
        }
        Cmd::Normalize {
            inputs,
            out,
            budget,
            entries,
        } => {
            let res = knockout::normalize::normalize_all(&inputs, &out, budget, entries.as_deref())?;
            for item in &res.items {
                println!(
                    "{:02}  {}  {}x{} -> {}x{}{}",
                    item.index,
                    item.src.display(),
                    item.src_size.0,
                    item.src_size.1,
                    item.dst_size.0,
                    item.dst_size.1,
                    if item.resized { "" } else { "  (unchanged size)" },
                );
            }
            if let Some(p) = &res.entries_written {
                println!("entries -> {}", p.display());
            }
            Ok(())
        }
    }
}

fn read_json<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}