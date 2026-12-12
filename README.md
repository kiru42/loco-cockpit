# loco-cockpit

An **experimental** port of a personal productivity cockpit (a web UI over a Markdown "second brain" kept in git) to
[Loco](https://loco.rs) 1.4 ("Rails for Rust": Axum 0.8 + SeaORM 2 + Tera 2), Rust 1.99+, SQLite, server-rendered
HTML forms and a small `app.js` (no frontend build).

It was written to compare frameworks on a real, non-trivial app: the same app was ported, feature for feature, to
Laravel for Go, Laravel for Rust, Phoenix LiveView and Loco. The original app stays in TypeScript.

> ⚠️ **Not maintained. No warranty. Not for production use as is.** Published as a reference for the comparison.
> Issues and PRs will most likely not be answered.

Version française : [README.fr.md](README.fr.md).

## Features

- **Todos** read from `Roadmap.md` files of a Markdown "second brain" (PARA layout: `areas/`, `projects/`, `resources/`,
  `archives/`): overdue / today / upcoming, add, edit, tick, postpone — every write is **one git commit** in the brain
  copy, with **Undo** (reverts that commit). Plain POST → redirect → GET, no JavaScript needed.
- **Today / Week** planner with capacity per weekday, **routines** (`[every:: …]`) with a routine log and streaks.
- **Brain** browser: folder tree, Markdown note reader (pulldown-cmark, raw HTML dropped), full-text search, link map.
- **Ask the brain** (optional: off unless an API key file is given; monthly spend cap and hourly rate limit).
- Goals, rewards (points), bookmarks, lists, weekly review.
- Web push (VAPID), FR/EN (server-side translation of the rendered page), colour palettes in CSS, installable PWA with
  an offline view and an offline tick queue.
- WhatsApp page behind a `WhatsAppClient` trait with an in-memory **fake client only** (`WHATSAPP_CLIENT=fake`, test and
  development only). No real WhatsApp client, no pairing.
- Auth: Cloudflare Access JWT verified **in the app** (outermost Axum layer, fail closed); a dev bypass only with
  `LOCO_ENV=development` bound to `127.0.0.1`. Loco's `forgery_protection` refuses cross-site form posts.
- Test keys of the fake Access team are generated when the tests run (no private key in the repo).

## Run it locally with the demo brain

Requirements: Rust 1.99+ (edition 2024), a C compiler, git, Python 3 (demo brain generator).

```sh
cargo test                               # tests run on the tiny fixture brain in tests/fixtures/brain
python3 demo/gen_brain.py demo-brain     # a FICTIONAL brain: 16 areas/projects, ~400 todos, ~300 notes (git repo)
LOCO_ENV=development ACCESS_DEV_BYPASS=true BRAIN_PATH=demo-brain cargo run -- start   # http://127.0.0.1:4386
```

`BRAIN_PATH` must point to a **copy** of a brain: the app commits into it (never pushes). The demo brain is fully
fictional. Private folders (`areas/family`, `areas/kids`, `areas/finance`, `projects/legal`, `resources/identity`) are
hidden unless `BRAIN_SHOW_PRIVATE=true`. Benchmark the release build only: the debug build is several times slower.

## Production notes

This export leaves out the private deploy script and systemd units (they describe one particular server). Build with
`cargo build --release` and run `cockpit-loco start` from a directory holding `config/` and `assets/`, with
`LOCO_ENV=production`, `DATABASE_URL`, `BRAIN_PATH`, `ACCESS_TEAM_DOMAIN`, `ACCESS_AUD`, `ACCESS_ALLOWED_EMAILS` (see
`config/production.yaml`).

Without `ACCESS_TEAM_DOMAIN` (https) + `ACCESS_AUD` the app refuses to start in production.

## Benchmarks

The same app was ported and measured four times, in the same session, with the same protocol (sister repos: [Laravel Go](https://github.com/kiru42/laravel-go-cockpit), [Laravel Rust](https://github.com/kiru42/laravel-rust-cockpit), [Phoenix](https://github.com/kiru42/phoenix-liveview-cockpit)). `bench/` holds the scripts and raw results of **this** port; the table below gives the medians of the four (shared 6-vCPU VPS, app limited to 2 CPUs, same fictional brain; method and min–max in each repo's `bench/results/summary.json`).

| Metric | [Laravel Go](https://github.com/kiru42/laravel-go-cockpit) | [Laravel Rust](https://github.com/kiru42/laravel-rust-cockpit) | [Phoenix](https://github.com/kiru42/phoenix-liveview-cockpit) | [Loco](https://github.com/kiru42/loco-cockpit) |
|---|---|---|---|---|
| Todos page (HTML), req/s at 16 connections | 43 | 66 | 6 | 86 |
| Todos page (HTML), p95 at 16 connections (ms) | 913 | 527 | 3,085 | 295 |
| Folders page, req/s at 16 connections | 51 | 95 | 15 | 226 |
| Idle memory after start, RSS (MB) | 31.6 | 33.9 | 218.7 | 20.3 |
| Peak memory under load, RSS (MB) | 108.6 | 409.6 | 477.3 | 125.4 |
| Startup to first 200 (ms) | 88 | 37 | 3,948 | 51 |
| Cold release build (s) | 191 | 748 | 130 | 518 |
| Dev rebuild after one edit (s) | 12.4 | 8.9 | 3.8 | 8.8 |
| Test suite run (s) | 25.0 | 16.0 | 22.8 | 18.3 |
| Shipped artefact (MB) | 46.1 | 48.5 | 91.9 | 30.6 |
| GitHub Actions CI, median (s) | 59 | 102 | 30 | 59 |

## License

MIT © 2026 Kiruban Premkumar — see [LICENSE](LICENSE). The application skeleton comes from the Loco starter
(`loco new`), Apache-2.0 — see [LICENSE-LOCO](LICENSE-LOCO).
