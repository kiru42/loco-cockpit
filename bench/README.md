# bench — Loco port

The scripts and the raw results of this port's measurements. The same protocol was run on four ports of the same app
in the same session ([Laravel Go](https://github.com/kiru42/laravel-go-cockpit), [Laravel Rust](https://github.com/kiru42/laravel-rust-cockpit), [Phoenix](https://github.com/kiru42/phoenix-liveview-cockpit)); the table of the four is in the top-level README, and every number of it comes from
`results/summary.json` of each repo.

- `scripts/gen_brain.py` — the fictional brain (seed 42) every port was measured on.
- `scripts/build.sh` / `build_dev.sh` — cold and incremental release builds, dev rebuild, test build and test run,
  pinned to 3 CPUs (`taskset -c 3-5`, 3 jobs, `nice 10`), private compile caches.
- `scripts/bench.py` + `write_bench.py` — runtime: startup, memory (RSS/PSS), read scenarios with
  [oha](https://github.com/hatoo/oha) 1.17 at concurrency 1/16/64 (3 runs × 30 s), writes (tick + undo, git commits).
  Each app runs in `systemd-run --scope -p AllowedCPUs=4-5 -p CPUQuota=200%`; oha is pinned to CPUs 0-3.
- `scripts/summarize.py`, `loc.py`, `deps_loc.py`, `machine.py` — aggregation, lines of code, dependencies, versions.
- `raw/` — every measurement of this port (key=value build logs, one JSON per load run), `results/summary.json` — medians.

Run (`W` = any scratch dir; `src/loco` = a copy of this repo, the frontend built if it has one; put the `oha` binary
in `bench/bin/`):

```sh
python3 bench/scripts/gen_brain.py "$W/brain-master" --today 2026-12-08
bash bench/scripts/build.sh loco "$W" && bash bench/scripts/build_dev.sh loco "$W"
python3 bench/scripts/bench.py "$W" --apps loco --runs 3 --duration 30
```
