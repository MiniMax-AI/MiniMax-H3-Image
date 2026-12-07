"""make_fixtures.py — regenerate the Rust parity fixtures with the reference Python.

Each scenario dir gets, from the real plan.py / bt.py:

    entries.json     the knockout input (3 candidates)
    schedule.jsonl   plan.py round-robin output
    key.json         plan.py sealed key
    votes.jsonl      confirmed votes (bt.py format), hand-built per scenario
    bt_output.json   bt.py --json fit result   <- the Rust fit must reproduce this
    bt_stdout.txt    bt.py human table         <- the Rust table must match
    theta.json       bt.py --strengths dump

The `continue` scenario also carries the greedy schedules (plan.py --mode greedy,
eps 0 and 0.1) that the Rust scheduler is checked against.

Note: bt.py's Zermelo is an in-place (Gauss-Seidel) sweep over alphabetically
sorted labels with recentering after the convergence check, so even all-TIE
votes land on asymmetric thetas (the first label takes every denominator with
stale opponent strengths). That is the tested reference behavior; the Rust port
reproduces it, and the fixtures pin it.

Blind-id layout (round-robin over [alpha, beta, gamma], X alternates per game):
    game % 3 == 0 -> pair X{i}/Y{i} = alpha vs beta
    game % 3 == 1 -> pair X{i}/Y{i} = gamma vs alpha   (odd game, swapped)
    game % 3 == 2 -> pair X{i}/Y{i} = beta  vs gamma
Vote lines reuse the first three pair ids; bt.py only unseals via the key.

usage: python make_fixtures.py [--scripts DIR]
       (default DIR: the bot-home skill's scripts/)
"""
import argparse
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

FIXTURES = Path(__file__).resolve().parent
SCRIPTS_DEFAULT = Path(
    r"C:\Users\Kai Yung\.orca\bots\comfyui\skills\visual-knockout\scripts"
)

ENTRIES = {
    "candidates": [
        {"label": "alpha", "images": ["img_alpha.png"]},
        {"label": "beta", "images": ["img_beta.png"]},
        {"label": "gamma", "images": ["img_gamma.png"]},
    ]
}


def pair_id(game):
    return f"X{game % 3}"


def votes_continue():
    # alpha 3 / beta 2 / gamma 1 wins; every arm appears in 4 games
    # (min-reps clear, gap small enough to land on CONTINUE with a next_pair).
    spec = [(0, "X0"), (1, "Y1"), (2, "Y2"), (3, "Y0"), (4, "Y1"), (5, "X2")]
    return [(g, w) for g, w in spec]


def votes_win():
    # 60 games per pair: alpha sweeps beta and gamma, beta beats gamma.
    # pair0 X0=alpha beats beta -> X0; pair1 X1=gamma, alpha wins -> Y1;
    # pair2 X2=beta beats gamma -> X2.  (15/pair lands CONTINUE at z=1.24,
    # 30/pair z=1.77, 60/pair z=2.52 -> WIN alpha; calibrated against bt.py.)
    winners = ["X0", "Y1", "X2"]
    return [(k, winners[k % 3]) for k in range(180)]


def votes_tie():
    # 300 games per pair, every vote a TIE -> SE(gap) 0.116 falls under the
    # 0.15 floor (120/pair leaves se_gap 0.184, still CONTINUE).
    return [(k, "TIE") for k in range(900)]


def vote_line(game, winner):
    i = game % 3
    a, b = f"X{i}", f"Y{i}"
    return {"game": game, "a": a, "b": b, "winner": winner, "confirmed": True}


def run(cmd, cwd):
    r = subprocess.run(cmd, cwd=cwd, capture_output=True, text=True)
    if r.returncode != 0:
        sys.exit(f"FAILED: {' '.join(map(str, cmd))}\n{r.stderr}")
    return r.stdout


def build_scenario(name, votes, scripts, greedy=False):
    work = Path(tempfile.mkdtemp(prefix=f"ko_{name}_"))
    (work / "entries.json").write_text(json.dumps(ENTRIES, indent=2), encoding="utf-8")
    votes_path = work / "votes.jsonl"
    votes_path.write_text(
        "\n".join(json.dumps(vote_line(g, w)) for g, w in votes) + "\n", encoding="utf-8"
    )

    plan_py = scripts / "plan.py"
    bt_py = scripts / "bt.py"
    run([sys.executable, plan_py, "entries.json", "--out", "schedule.jsonl",
         "--key", "key.json"], work)
    stdout = run([sys.executable, bt_py, "votes.jsonl", "--key", "key.json",
                  "--json", "bt_output.json", "--strengths", "theta.json"], work)

    out = FIXTURES / name
    out.mkdir(exist_ok=True)
    for f in ("entries.json", "schedule.jsonl", "key.json", "votes.jsonl",
              "bt_output.json", "theta.json"):
        shutil.copy(work / f, out / f)
    (out / "bt_stdout.txt").write_text(stdout.replace("\r\n", "\n"), encoding="utf-8")

    if greedy:
        run([sys.executable, plan_py, "entries.json", "--out", "g_schedule.jsonl",
             "--key", "g_key.json", "--mode", "greedy", "--eps", "0", "--seed", "0",
             "--strengths", "theta.json"], work)
        run([sys.executable, plan_py, "entries.json", "--out", "greedy_schedule.jsonl",
             "--key", "greedy_key.json", "--mode", "greedy", "--eps", "0.1",
             "--seed", "0", "--strengths", "theta.json"], work)
        for f in ("g_schedule.jsonl", "g_key.json",
                  "greedy_schedule.jsonl", "greedy_key.json"):
            shutil.copy(work / f, out / f)

    decision = json.loads((out / "bt_output.json").read_text(encoding="utf-8"))["decision"]
    print(f"{name:10s} votes={len(votes):4d}  decision={decision}")
    shutil.rmtree(work)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--scripts", default=str(SCRIPTS_DEFAULT))
    args = ap.parse_args()
    scripts = Path(args.scripts)

    build_scenario("continue", votes_continue(), scripts, greedy=True)
    build_scenario("win", votes_win(), scripts)
    build_scenario("tie", votes_tie(), scripts)


if __name__ == "__main__":
    main()