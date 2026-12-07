# knockout

Blind pairwise knockout for visual candidates — the Rust engine behind the
`visual-knockout` skill. N candidates, every pair judged in both display
orders, swap-confirmed votes, Bradley–Terry ranking with Fisher confidence
intervals, and sequential stop rules so a decisive pair costs ~2 judgments.

**The agent drives, the owner judges.** The binary owns the algorithm, the
schedule, the sealed key, the vote ledger, and the stop rules. Each pair
surfaces to the judge (chat, terminal, wherever the agent is); the judge says
left/right/tie, and that is the only human input. `duel` is not a TUI — it is
a pair-at-a-time interface the agent calls:

```
knockout duel --next            # the next unjudged game: blind ids, image paths, both orders
knockout duel --vote 3 X        # one order's verdict, in blind labels
knockout duel --status          # games left, resume state
knockout fit votes.jsonl --key key.json
```

Everything is JSONL in, JSON out; `--next`/`--vote`/`--status` are scriptable.

## Commands

### `knockout plan` — schedule + sealed key

```
knockout plan entries.json [--out schedule.jsonl] [--key key.json]
                     [--mode round-robin|greedy] [--eps 0.1] [--seed 0]
                     [--strengths theta.json]
```

`entries.json`: `{"candidates": [{"label": "gear-a", "images": ["f62_01.png"]}, ...]}`.
Round-robin: every pair once, blind X/Y labels, X/Y alternating per game.
Greedy: pairs ordered murkiest-first by |θ gap| from a previous fit's
`--strengths`, ε-greedy escape (0.1), every pair once. Writes the schedule
(the judge sees ids + image paths) and the key (ids -> labels — seal it away
from the judge).

### `knockout duel` — the pair-at-a-time interface

```
knockout duel --next [--schedule schedule.jsonl] [--orders orders.jsonl] [--votes votes.jsonl]
knockout duel --vote <GAME> <X|Y|TIE> [--order XY|YX]
knockout duel --status
```

`--next` prints the first game with an unjudged order: blind `x`/`y` ids and
image paths, both orders with their left/right mapping, what is recorded so
far, and `next_order` with the exact `show` block to put in front of the
judge. No candidate labels — blind in the output too.

`--vote <game> <winner>` records one order's verdict. The winner is the
**winning side's blind id** (`X3`/`Y3`, or bare `X`/`Y` resolved against the
game, or `TIE`). The agent translates the judge's LEFT/RIGHT through the
`show` block. When both orders are in, the game is **swap-confirmed**: the
same side winning in both orders is the verdict; any disagreement is a TIE
(position bias cancels itself). The confirmed line lands in `votes.jsonl`
immediately (bt.py-compatible), so the Python fallback can fit the same file.

`--order` is optional: the default is the game's first unrecorded order, so
the `--next` -> show -> `--vote` loop needs nothing else. Pass `--order`
explicitly to re-record an order (last line wins; the confirmation recomputes).

The ledger is append-only and crash-safe: the agent may die mid-knockout and
`--next`/`--status` pick up where it left off; a confirmed line a crash
left missing is healed on the next load.

### `knockout fit` — the algorithm

```
knockout fit votes.jsonl [--key key.json] [--gate 2.5] [--se-floor 0.15]
                        [--min-reps 2] [--rep-cap 0]
                        [--json out.json] [--strengths theta.json]
```

Votes + key -> unseal -> Zermelo BT-MLE -> Fisher SEs -> ranking + decision:
CONTINUE (with the next murkiest pair) / WIN <label> / TIE <a> ~ <b>.
`--strengths` feeds the next `plan --mode greedy` batch. Prints bt.py's
table; `--json` writes bt.py's shape.

Stop rules: gap-gate |Δθ| > gate·SE(gap) (2.5, sequential-corrected for
peeking) -> WIN; SE(gap) < floor (0.15) -> declared TIE; min-reps (2 games
per arm) before any decision; `--rep-cap N` backstop — when set and the cap
is reached with the gap still open, the leader wins instead of scheduling
yet another murky pair (0 = off, bt.py parity).

### `knockout frames` — matched frames from videos

```
knockout frames v1.mp4 v2.mp4 [...] --times 0.5,1.5 [--crop iw/2:ih/2:iw/4:ih/4]
                     [--out frames] [--entries entries.json]
```

Same timestamps, same crop, PNG, per candidate into `<out>/<NN>/` (NN =
input order — opaque on purpose, so the blind pipeline leaks no candidate
names through directory names). `--entries` writes the `entries.json` for
`plan`. ffmpeg on PATH; `--crop` passes through to ffmpeg's crop filter.

### `knockout normalize` — fair pixel counts

```
knockout normalize inputs... [--out normalized] [--budget 589824] [--entries out.json]
```

Resize each image to the total-pixel budget (default 768×768 = 589824,
Lanczos3, never upscale), out as PNG; originals untouched. Inputs are images
and/or `entries.json` files; flat `<out>/<NN>.png` names keep the pipeline
blind, and an entries input (or `--entries`) rewrites the candidate map
(default `<out>/entries.json`).

## Files

| file | what | written by |
|---|---|---|
| `entries.json` | candidates + images | you / `frames --entries` / `normalize` |
| `schedule.jsonl` | games: blind ids, images, orders | `plan` |
| `key.json` | blind id -> candidate (sealed) | `plan` |
| `orders.jsonl` | one line per order verdict | `duel --vote` |
| `votes.jsonl` | confirmed games (bt.py format) | `duel --vote` (healed on load) |

## The agent loop

```
knockout frames clips... --times T --entries entries.json   # video only
knockout normalize entries.json --out normalized            # optional
knockout plan normalized/entries.json --out schedule.jsonl --key key.json

loop:
  knockout duel --next                 # {"game":N, "show":{left,right}, "next_order":...}
  show the judge show.left / show.right (per next_order)
  judge says LEFT / RIGHT / TIE
    LEFT  -> show.left.id     RIGHT -> show.right.id
  knockout duel --vote N <that id>    # "confirmed" non-null once both orders are in
until --next says done

knockout fit votes.jsonl --key key.json --json fit.json --strengths theta.json
# CONTINUE -> judge the named pair (or plan --mode greedy --strengths theta.json)
```

## Build

```
cargo build --release          # target\release\knockout.exe
.\build.ps1                    # same, one command
.\build.ps1 -Install           # + copy into the skill dir in the bot home
```

The skill copy lives at `C:\Users\Kai Yung\.orca\bots\comfyui\skills\
visual-knockout\` (binary + `build.ps1` there too). The skill's `scripts/`
(`plan.py`, `bt.py`) stay as reference and fallback: `votes.jsonl` is
bt.py-compatible, so `python scripts\bt.py votes.jsonl --key key.json` fits
the same ledger.

## Tests and parity

```
cargo test                     # unit + integration
pwsh -File scripts\e2e_smoke.ps1   # full lifecycle against the release binary
```

The fit is a port of the skill's reference `bt.py`, pinned by fixtures in
`fixtures/` generated with the real Python (`fixtures\make_fixtures.py`
needs the bot-home `scripts/`): three scenarios (CONTINUE / WIN / TIE)
compared on the JSON output, the strengths dump, the stdout table, and the
round-robin and greedy schedules. `e2e_smoke.ps1` re-checks parity live on
fresh votes, plus normalize budgets, blind leakage, mid-loop resume, and
frames on a real video.

Port notes (the reference's warts, kept or fixed):

- **Zermelo is an in-place Gauss-Seidel sweep** over alphabetically sorted
  labels with recentering after the convergence check — even all-TIE votes
  land on asymmetric thetas. Ported exactly; the fixtures pin it.
- **`plan.py` greedy off-by-one (fixed)**: `while len(games) < len(pairs)`
  halts at half the pairs because the pool shrinks as pairs are removed —
  the comment always said "every pair once". Fixed in the Rust loop and in
  the bot-home `plan.py`; fixtures regenerated.
- **Rep cap**: bt.py leaves the backstop to the protocol; `--rep-cap`
  adds it to the binary (default 0 = off, so default-fit parity holds).
- **ε-greedy escape RNG**: Rust SplitMix64, seeded by `--seed` — the escape
  *picks* may differ from Python's Mersenne Twister, the distribution does
  not. eps 0 schedules are bit-identical (no rng consulted).