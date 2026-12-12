#!/usr/bin/env python3
"""Aggregate raw bench outputs into results/summary.json and results/SUMMARY.md (every number the article may cite).

Usage: python3 summarize.py
Medians over runs; min/max kept to show the noise of a shared VPS. The 2-way results of 2026-12-07 (Go vs Rust only)
are kept unchanged in history/2026-12-07-go-vs-rust/.
"""
import glob, json, os, re, statistics as st

HERE = os.path.dirname(os.path.abspath(__file__))
B = os.path.dirname(HERE); RAW = os.path.join(B, "raw"); RES = os.path.join(B, "results")
os.makedirs(RES, exist_ok=True)
LANGS = ("go", "rust", "phoenix", "loco")
NAMES = {"go": "Laravel Go", "rust": "Laravel Rust", "phoenix": "Phoenix", "loco": "Loco"}
REPO = {l: f"cockpit-{l}" for l in LANGS}
med = lambda xs: st.median(xs) if xs else None
r1 = lambda x, n=1: None if x is None else round(x, n)
rng = lambda xs: {"median": r1(med(xs), 2), "min": r1(min(xs), 2), "max": r1(max(xs), 2), "n": len(xs)} if xs else None

def kv(path):
    d = {}
    for l in open(path):
        if "=" in l:
            k, v = l.strip().split("=", 1)
            d[k] = float(v) if re.fullmatch(r"-?\d+(\.\d+)?", v) else v
    return d

S = {"title": "One app, four frameworks: Laravel for Go, Laravel for Rust, Phoenix LiveView, Loco (cockpit ports)",
     "machine": json.load(open(os.path.join(RAW, "machine.json"))) if os.path.exists(os.path.join(RAW, "machine.json")) else {},
     "history": "history/2026-12-07-go-vs-rust/ (first 2-way run, same protocol, Go and Rust only)"}

# ---------- builds ----------
builds = {}
for lang in LANGS:
    runs = [kv(p) for p in sorted(glob.glob(os.path.join(RAW, f"build-{lang}-[0-9].txt")))]
    runs = [r for r in runs if "cache_total_bytes" in r]  # complete runs only
    if not runs: continue
    g = lambda k: [r[k] for r in runs if k in r]
    if lang == "phoenix":
        cold = [r["cold_compile_wall_s"] + r["release_assemble_wall_s"] for r in runs]
        peak = max(g("cold_compile_peak_rss_kb"))
    else:
        cold = g("cold_release_wall_s"); peak = max(g("cold_release_peak_rss_kb"))
    incr = [r[f"incr_release_{i}_wall_s"] for r in runs for i in (1, 2, 3) if f"incr_release_{i}_wall_s" in r]
    tests = [r[f"test_run_{i}_wall_s"] for r in runs for i in (1, 2, 3) if f"test_run_{i}_wall_s" in r]
    b = {"runs": len(runs), "cold_release_build_s": rng(cold), "cold_release_peak_rss_mb": r1(peak / 1024, 0),
         "incremental_release_build_s": rng(incr), "cold_test_build_s": rng(g("cold_test_build_wall_s")),
         "test_suite_run_s": rng(tests), "frontend_build_s": rng(g("frontend_build_wall_s")),
         "build_cache_after_release_gb": r1(med(g("cache_after_release_bytes")) / 1e9, 2),
         "build_cache_release_plus_tests_gb": r1(med(g("cache_total_bytes")) / 1e9, 2),
         "loadavg_before_runs": [r.get("loadavg_before") for r in runs], "loadavg_after_runs": [r.get("loadavg_after") for r in runs],
         "toolchain": runs[0].get("go_version") or runs[0].get("rustc_version") or f"elixir {runs[0].get('elixir_version')} / otp {runs[0].get('otp_version')}"}
    if lang == "phoenix":
        b["cold_compile_s"] = rng(g("cold_compile_wall_s")); b["release_assemble_s"] = rng(g("release_assemble_wall_s"))
        b["artefact_mb"] = r1(runs[0]["release_dir_bytes"] / 1e6)
        b["artefact_kind"] = "mix release directory (ERTS included)"
        b["release_erts_mb"] = r1(runs[0]["release_erts_bytes"] / 1e6)
    else:
        b["artefact_mb"] = r1(runs[0]["binary_shipped_bytes"] / 1e6)
        b["artefact_kind"] = "binary as shipped" + (" (-ldflags '-s -w')" if lang == "go" else " (release profile" + (", strip=debuginfo)" if lang == "loco" else ")"))
        if "binary_stripped_bytes" in runs[0]: b["binary_stripped_mb"] = r1(runs[0]["binary_stripped_bytes"] / 1e6)
        if "binary_unstripped_bytes" in runs[0]: b["binary_unstripped_mb"] = r1(runs[0]["binary_unstripped_bytes"] / 1e6)
        b["runtime_files_mb"] = r1(runs[0]["runtime_files_bytes"] / 1e6, 2)
        b["runtime_files_kind"] = {"go": "public/build + resources/views", "rust": "public + resources/views", "loco": "assets + config"}[lang]
    dp = os.path.join(RAW, f"build-dev-{lang}.txt")
    if os.path.exists(dp):
        dv = kv(dp); xs = [dv[f"incr_debug_{i}_wall_s"] for i in (1, 2, 3) if f"incr_debug_{i}_wall_s" in dv]
        b["incremental_debug_build_s"] = rng(xs)
        b["first_debug_build_s"] = dv.get("first_debug_build_wall_s")
    builds[lang] = b
S["build"] = builds
S["build_method"] = (
    "Release build from a fresh `git archive` copy of main with private, empty compile caches (GOCACHE / CARGO_TARGET_DIR "
    "+ CARGO_BUILD_BUILD_DIR / Mix _build), downloaded sources already present (no network). All pinned to the same 3 CPUs "
    "(taskset -c 3-5), 3 parallel jobs (go -p 3, CARGO_BUILD_JOBS=3, 3 BEAM schedulers), nice 10, 2 runs each, one "
    "compiler at a time. Go: CGO_ENABLED=0 go build -trimpath -ldflags '-s -w'. Rust and Loco: cargo build --release --locked. "
    "Phoenix: MIX_ENV=prod mix compile + mix release (cold release = both); mix assets.deploy (tailwind + esbuild + digest) "
    "is timed apart as the frontend build, like npm run build (Vite) for the two Inertia ports; Loco has no frontend build. "
    "Incremental = add one public item to the todos handler / LiveView, rebuild the release (3 edits per run). Cold test "
    "build = go test -run NONE ./... / cargo test --no-run / MIX_ENV=test mix compile, after the release build. Test suite "
    "run = go test -count=1 ./... / cargo test / mix test, already compiled. Dev loop (build_dev.sh) = go build / cargo "
    "build (debug) / MIX_ENV=dev mix compile after the same kind of edit.")

# ---------- CI ----------
ci = {}
for lang in LANGS:
    p = os.path.join(RAW, f"ci-timing-{REPO[lang]}.json")
    if os.path.exists(p):
        v = [x["run_duration_ms"] / 1000 for x in json.load(open(p)) if x.get("run_duration_ms")]
        ci[lang] = {"n": len(v), "median_s": med(v), "min_s": min(v), "max_s": max(v)}
S["ci"] = ci
S["ci_method"] = ("GitHub Actions run wall time (timing API run_duration_ms) of every successful push run on main of the "
                  "private repos (GitHub-hosted runners, warm caches: setup-go / Swatinem rust-cache / actions/cache on "
                  "deps+_build). The workflows do not do the same work: Go = 1 job (frontend check/test/build + vet + tests "
                  "+ build); Rust = 2 parallel jobs (Rust fmt/clippy/tests + frontend); Phoenix = 1 job (format, compile "
                  "--warnings-as-errors, mix test, no release); Loco = 1 job (fmt, clippy, tests).")

# ---------- LOC + deps ----------
S["loc"] = {}
for lang in LANGS:
    p = os.path.join(RAW, f"loc-{lang}.json")
    if os.path.exists(p):
        S["loc"][lang] = {k: v["code"] for k, v in json.load(open(p))["categories"].items()}
S["loc_method"] = ("scripts/loc.py on clean `git archive` copies: non-blank, non-comment lines (Elixir @moduledoc/@doc "
                   "heredocs count as comments, like Rust /// docs); Rust #[cfg(test)] modules count as tests; Phoenix "
                   "LiveView ~H templates live inside .ex files and count as backend; vendored JS and fixtures excluded.")
S["deps"] = {l: json.load(open(os.path.join(RAW, f"deps-{l}.json"))) for l in LANGS if os.path.exists(os.path.join(RAW, f"deps-{l}.json"))}

# ---------- runtime ----------
R = os.path.join(RAW, "runtime")
if os.path.isdir(R) and os.path.exists(os.path.join(R, "env.json")):
    rt = {}
    mb = lambda kb: r1(kb / 1024)
    for lang in LANGS:
        p = os.path.join(R, f"startup-{lang}.json")
        if os.path.exists(p):
            s = json.load(open(p))
            rt.setdefault(lang, {})["startup_ms"] = {"median": r1(s["median_ms"]), "min": r1(s["min_ms"]), "max": r1(s["max_ms"]), "n": len(s["runs"])}
            rt[lang]["startup_rss_mb_median"] = mb(med([x["vmrss_kb"] for x in s["runs"]]))
            rt[lang]["startup_pss_mb_median"] = mb(med([x["pss_kb"] for x in s["runs"]]))
    for tag in ("idle-after-start", "idle-after-load", "idle-60s-after-load", "idle-after-write"):
        p = os.path.join(R, tag + ".json")
        if os.path.exists(p):
            for lang, m in json.load(open(p)).items():
                rt.setdefault(lang, {})[tag.replace("-", "_")] = {"rss_mb": mb(m["vmrss_kb"]), "pss_mb": mb(m["pss_kb"]),
                                                                  "threads": m["threads"], "procs": m.get("procs", 1)}
    load = {}
    for p in glob.glob(os.path.join(R, "load-*.json")):
        d = json.load(open(p)); load.setdefault((d["app"], d["scenario"], d["concurrency"]), []).append(d)
    table = []
    for (app, sc, c), runs in sorted(load.items(), key=lambda x: (x[0][1], x[0][2], LANGS.index(x[0][0]))):
        f = lambda k: [x[k] for x in runs]
        table.append({"app": app, "scenario": sc, "concurrency": c, "runs": len(runs),
                      "rps_median": r1(med(f("rps"))), "rps_min": r1(min(f("rps"))), "rps_max": r1(max(f("rps"))),
                      "p50_ms": r1(med(f("p50_ms")), 2), "p95_ms": r1(med(f("p95_ms")), 2), "p99_ms": r1(med(f("p99_ms")), 2),
                      "p99_ms_min": r1(min(f("p99_ms")), 2), "p99_ms_max": r1(max(f("p99_ms")), 2),
                      "requests_total": sum(f("requests")), "non_2xx_total": sum(f("non_2xx")), "errors_total": sum(f("errors")),
                      "status_codes": {k: sum(x["status_codes"].get(k, 0) for x in runs) for k in sorted({k for x in runs for k in x["status_codes"]})},
                      "cpu_ms_per_1k_req": r1(med(f("cpu_ms_per_1k_req"))), "peak_rss_mb": r1(max(f("peak_vmrss_kb")) / 1024),
                      "loadavg_1m_before_runs": [x["loadavg_before"][0] for x in runs]})
    rt["load"] = table
    for lang in LANGS:
        xs = [x["peak_rss_mb"] for x in table if x["app"] == lang]
        if xs: rt.setdefault(lang, {})["peak_rss_under_load_mb"] = max(xs)
    chk = os.path.join(R, "response-check.json")
    if os.path.exists(chk): rt["response_check"] = json.load(open(chk))
    w = {}
    for p in glob.glob(os.path.join(R, "write-*.json")):
        d = json.load(open(p))
        w[f"{d['app']}_c{d['concurrency']}"] = {k: d.get(k) for k in ("writes_ok", "failures", "writes_per_s", "tick_post_ms", "undo_post_ms",
                                                                       "tick_cycle_ms", "undo_cycle_ms", "ws_join_ms", "cpu_s", "wall_s", "fail_samples")}
    rt["write"] = w
    for f in ("env.json", "env-end.json"):
        if os.path.exists(os.path.join(R, f)): rt[f[:-5]] = json.load(open(os.path.join(R, f)))
    # BEAM sensitivity (same session, Phoenix only): default scheduler busy-wait vs +sbwt none
    sens = {}
    for v in ("default", "sbwt-none"):
        rows = {}
        for p in glob.glob(os.path.join(RAW, f"runtime-beam-{v}", "load-*.json")):
            d = json.load(open(p)); rows.setdefault(d["scenario"], []).append(d)
        if rows:
            sens[v] = {sc: {"rps_median": r1(med([x["rps"] for x in xs])), "cpu_ms_per_1k_req": r1(med([x["cpu_ms_per_1k_req"] for x in xs])),
                            "p95_ms": r1(med([x["p95_ms"] for x in xs]), 2), "runs": len(xs)} for sc, xs in rows.items()}
    if sens:
        rt["beam_sensitivity"] = sens
        rt["beam_sensitivity_method"] = ("Phoenix only, after the main run, c16, 2 runs x 30 s: release as benchmarked vs the same with "
                                         "ELIXIR_ERL_OPTIONS='+sbwt none +sbwtdcpu none +sbwtdio none' (no scheduler busy-wait).")
    rr = os.path.join(RAW, "runtime-phoenix-write-rerun", "write-phoenix-c4.json")
    if os.path.exists(rr):
        d = json.load(open(rr)); rt["phoenix_write_c4_rerun"] = {k: d[k] for k in ("writes_ok", "failures", "iterations_per_worker", "tick_cycle_ms")}
    pf = os.path.join(RAW, "runtime-phoenix-write-postfix")
    if os.path.isdir(pf):  # after the lock fix (cockpit-phoenix #34/#35), same scenario, 60 iterations, write only
        rt["phoenix_write_postfix"] = {f"c{c}": {k: d[k] for k in ("writes_ok", "failures", "iterations_per_worker", "writes_per_s", "tick_cycle_ms", "undo_cycle_ms")}
                                       for c in (1, 4) for d in [json.load(open(os.path.join(pf, f"write-phoenix-c{c}.json")))]}
    tot = lambda a: sum(x["non_2xx_total"] for x in table if x["app"] == a)
    rt["non_2xx_total"] = {a: tot(a) for a in LANGS}
    rt["requests_total"] = {a: sum(x["requests_total"] for x in table if x["app"] == a) for a in LANGS}
    S["runtime"] = rt
S["runtime_method"] = (
    "Release builds (Go, Rust, Loco binaries; Phoenix mix release), each in a transient systemd scope AllowedCPUs=4-5 "
    "CPUQuota=200% under nice 10, bound to 127.0.0.1 with the dev Access bypass: Go/Rust APP_ENV=local, Loco "
    "LOCO_ENV=development (same release binary), Phoenix = prod release with a one-line bench patch that accepts the "
    "bypass on 127.0.0.1 (bench-patch-phoenix.diff, also logger level warning as LOG_LEVEL=warning for the others). Ports "
    "4480 / 4490 / 4580 / 4590. Each app has its own SQLite file and its own copy of the same fictional brain "
    "(gen_brain.py, seed 42, --today 2026-12-08). oha 1.17 pinned to CPUs 0-3 (nice 10), keep-alive, one session cookie "
    "reused; 3 s warm-up then 30 s per run, 3 runs, app order rotated per run; medians. CPU = utime+stime delta of every "
    "process of the app's session from /proc/<pid>/stat per 1000 requests (the BEAM release = beam.smp + "
    "erl_child_setup). RSS = sum of VmRSS, PSS = sum of smaps_rollup Pss over the same processes; peak = 4 Hz RSS "
    "sampling during runs. Startup = spawn (taskset 4-5) to first 200 on /healthz, 10 runs. Writes: tick + undo (each a "
    "git commit) through each app's real UI flow (Inertia POST + GET, HTML form POST + GET, LiveView websocket event), "
    "1 and 4 concurrent workers on different Roadmap files, 60 iterations each.")
S["notes"] = [
    "Shared 6-vCPU VPS: production services (incl. the four ports' own prod/dev instances) and other jobs ran during every measurement; load average logged per run. Compare medians and read the min-max spread.",
    "Phoenix pages are LiveViews: a browser visit = this HTTP render + a websocket mount that renders again. The load scenarios measure the HTTP render only; ws_join_ms in the write test measures the mount.",
    "Inertia JSON (X-Inertia GET) exists only for the two Laravel ports.",
    "Caching differs and is part of each port's design: Phoenix and Loco keep the note library (search, note pages, map) in memory, keyed by the brain's git HEAD; Go and Rust re-read and parse it on every request. The todos and folders pages re-read the brain from disk in all four ports, hence low absolute throughput on 2 CPUs: compare frameworks on those pages, read search/note as 'with vs without a cache'.",
    "In the main run, Phoenix writes with 4 concurrent LiveViews failed part of the time: the port's write lock (`:global.trans({Write, :brain}, ...)`) used a constant requester id, so it excluded nobody (checked in erl) and concurrent git commits raced -> `brain write failed: :git` -> the LiveView crashed and the client rejoined. Main run: see write.phoenix_c4; a 10-iteration re-run in raw/runtime-phoenix-write-rerun/ failed less often: the failure count is not a stable metric, the bug is. Compare write latency on 1 writer. Fixed before publication (cockpit-phoenix #34, PR #35: requester = self()); the write scenario alone re-run on the fixed release (raw/runtime-phoenix-write-postfix/, same fictional brain, 60 iterations) has 0 failures with 1 and 4 writers (runtime.phoenix_write_postfix). The other numbers are those of the main run, not re-measured.",
    "500s on the Laravel ports under concurrency = SQLite `database is locked` on the session row (SESSION_DRIVER=database, one session cookie shared by all load connections); Phoenix and Loco keep no session row.",
    "Write cycle: Go/Rust/Loco = POST + the GET that follows (PRG); Phoenix = one websocket event whose reply carries the re-rendered diff. With 4 workers, Phoenix also re-renders every open LiveView after each commit (live updates of other tabs).",
]
json.dump(S, open(os.path.join(RES, "summary.json"), "w"), indent=1, ensure_ascii=False)

# ---------- Markdown ----------
L = [f"# Bench results — {S['title']}", "",
     "Generated by `scripts/summarize.py` from `raw/`. Medians unless stated; [min–max] over runs. "
     "The first 2-way run (Go vs Rust) is kept in `history/2026-12-07-go-vs-rust/`.", ""]
m = S["machine"]
if m: L += ["## Machine and versions", ""] + [f"- {k}: {v}" for k, v in m.items()] + [""]
hdr = "| Metric | " + " | ".join(NAMES[l] for l in LANGS) + " | Unit |"
sep = "|---|" + "---|" * len(LANGS) + "---|"
fmt = lambda d: "—" if not d else f"{d['median']:.1f} [{d['min']:.1f}–{d['max']:.1f}]"
if builds:
    L += [f"## Build ({', '.join(f'{NAMES[l]} {builds[l]['runs']} runs' for l in LANGS if l in builds)})", "", hdr, sep]
    for k, lab in (("cold_release_build_s", "Cold release build"), ("incremental_release_build_s", "Incremental release build (1 handler edited)"),
                   ("incremental_debug_build_s", "Incremental dev build (debug / MIX_ENV=dev)"), ("frontend_build_s", "Frontend/asset build"),
                   ("cold_test_build_s", "Cold test build"), ("test_suite_run_s", "Test suite run (compiled)")):
        L.append(f"| {lab} | " + " | ".join(fmt(builds.get(l, {}).get(k)) for l in LANGS) + " | s |")
    for k, lab, u in (("cold_release_peak_rss_mb", "Peak RSS of one compiler process (cold release)", "MB"),
                      ("artefact_mb", "Release artefact (binary; Phoenix: release dir with ERTS)", "MB"),
                      ("runtime_files_mb", "Files shipped next to the binary", "MB"),
                      ("build_cache_after_release_gb", "Build cache after release build", "GB"),
                      ("build_cache_release_plus_tests_gb", "Build cache release + tests", "GB")):
        L.append(f"| {lab} | " + " | ".join(str(builds.get(l, {}).get(k, "—")) for l in LANGS) + f" | {u} |")
    L += ["", "Method: " + S["build_method"], ""]
if ci:
    L += ["## CI (GitHub Actions)", "", "| | " + " | ".join(NAMES[l] for l in LANGS) + " |", "|---|" + "---|" * len(LANGS),
          "| Successful push runs on main | " + " | ".join(str(ci.get(l, {}).get("n", "—")) for l in LANGS) + " |",
          "| Median wall time (s) | " + " | ".join(str(ci.get(l, {}).get("median_s", "—")) for l in LANGS) + " |",
          "| Min–max (s) | " + " | ".join(f"{ci[l]['min_s']}–{ci[l]['max_s']}" if l in ci else "—" for l in LANGS) + " |", "",
          "Method: " + S["ci_method"], ""]
if S["loc"]:
    cats = ("backend", "backend_tests", "frontend", "frontend_tests", "templates", "css")
    L += ["## Lines of code (non-blank, non-comment)", "", "| Category | " + " | ".join(NAMES[l] for l in LANGS) + " |", "|---|" + "---|" * len(LANGS)]
    for cat in cats:
        L.append(f"| {cat} | " + " | ".join(str(S["loc"].get(l, {}).get(cat, 0)) for l in LANGS) + " |")
    L += ["", "Method: " + S["loc_method"], ""]
d = S["deps"]
if d:
    L += ["## Dependencies", "", "| | " + " | ".join(NAMES[l] for l in LANGS) + " |", "|---|" + "---|" * len(LANGS),
          "| Direct (go.mod / Cargo.toml normal deps / mix.exs deps) | " + " | ".join(str(d.get(l, {}).get("direct", "—")) for l in LANGS) + " |",
          "| In the artefact (Go modules linked / crates in cargo tree -e normal / hex packages in the release) | " + " | ".join(str(d.get(l, {}).get("in_artifact", "—")) for l in LANGS) + " |",
          "| Whole lock graph (go list -m all / Cargo.lock / mix.lock) | " + " | ".join(str(d.get(l, {}).get("lock_packages", "—")) for l in LANGS) + " |",
          "| npm (direct + dev / lock packages) | " + " | ".join(f"{d[l]['npm']['direct']}+{d[l]['npm']['dev']} / {d[l]['npm']['lock_packages']}" if "npm" in d.get(l, {}) else "none" for l in LANGS) + " |", ""]
if "runtime" in S:
    rt = S["runtime"]
    g = lambda l, *ks: (lambda v: v)(__import__("functools").reduce(lambda a, k: (a or {}).get(k) if isinstance(a, dict) else None, ks, rt.get(l)))
    L += ["## Runtime", "", hdr, sep]
    L.append("| Startup to first 200 /healthz (median [min–max], n=10) | " + " | ".join(
        f"{g(l,'startup_ms','median')} [{g(l,'startup_ms','min')}–{g(l,'startup_ms','max')}]" if g(l, "startup_ms") else "—" for l in LANGS) + " | ms |")
    for tag, lab in (("idle_after_start", "Idle 5 s after start"), ("idle_after_load", "Idle 10 s after the load"),
                     ("idle_60s_after_load", "Idle 60 s after the load"), ("idle_after_write", "After the writes")):
        L.append(f"| {lab}: RSS / PSS | " + " | ".join(f"{g(l,tag,'rss_mb')} / {g(l,tag,'pss_mb')}" if g(l, tag) else "—" for l in LANGS) + " | MB |")
        L.append(f"| {lab}: threads (processes) | " + " | ".join(f"{g(l,tag,'threads')} ({g(l,tag,'procs')})" if g(l, tag) else "—" for l in LANGS) + " | |")
    L.append("| Peak RSS under load (all scenarios) | " + " | ".join(str(g(l, "peak_rss_under_load_mb")) for l in LANGS) + " | MB |")
    if rt.get("load"):
        idx = {(x["app"], x["scenario"], x["concurrency"]): x for x in rt["load"]}
        L += ["", "### Load (oha, 30 s × 3 runs, medians)", "",
              "| Scenario | c | " + " | ".join(f"{NAMES[l]} RPS [min–max]" for l in LANGS) + " |", "|---|---|" + "---|" * len(LANGS)]
        scs = ("healthz", "todos_html", "todos_inertia_json", "folders_html", "search_html", "note_html")
        for sc in scs:
            for c in (1, 16, 64):
                if not any((l, sc, c) in idx for l in LANGS): continue
                L.append(f"| {sc} | {c} | " + " | ".join(
                    f"{idx[(l,sc,c)]['rps_median']:.0f} [{idx[(l,sc,c)]['rps_min']:.0f}–{idx[(l,sc,c)]['rps_max']:.0f}]" if (l, sc, c) in idx else "—" for l in LANGS) + " |")
        L += ["", "| Scenario | c | " + " | ".join(f"{NAMES[l]} p50/p95/p99 ms" for l in LANGS) + " |", "|---|---|" + "---|" * len(LANGS)]
        for sc in scs:
            for c in (1, 16, 64):
                if not any((l, sc, c) in idx for l in LANGS): continue
                L.append(f"| {sc} | {c} | " + " | ".join(
                    f"{idx[(l,sc,c)]['p50_ms']}/{idx[(l,sc,c)]['p95_ms']}/{idx[(l,sc,c)]['p99_ms']}" if (l, sc, c) in idx else "—" for l in LANGS) + " |")
        L += ["", "| Scenario | c | " + " | ".join(f"{NAMES[l]} CPU ms/1k req" for l in LANGS) + " | non-2xx+errors (" + "/".join(LANGS) + ") |",
              "|---|---|" + "---|" * len(LANGS) + "---|"]
        for sc in scs:
            for c in (1, 16, 64):
                if not any((l, sc, c) in idx for l in LANGS): continue
                L.append(f"| {sc} | {c} | " + " | ".join(str(idx[(l, sc, c)]["cpu_ms_per_1k_req"]) if (l, sc, c) in idx else "—" for l in LANGS)
                         + " | " + "/".join(str(idx[(l, sc, c)]["non_2xx_total"] + idx[(l, sc, c)]["errors_total"]) if (l, sc, c) in idx else "—" for l in LANGS) + " |")
    if rt.get("response_check"):
        L += ["", "Response check (status, bytes) before load: " + json.dumps(rt["response_check"])]
    if rt.get("write"):
        f3 = lambda t: f"{r1(t['p50'])}/{r1(t['p95'])}/{r1(t['p99'])}" if t and t.get("p50") is not None else "—"
        L += ["", "### Writes (tick + undo, each a git commit)", "",
              "| App | workers | ok | failures | writes/s | tick cycle p50/p95/p99 ms | undo cycle p50/p95/p99 ms | tick POST alone p50/p95/p99 ms |", "|---|---|---|---|---|---|---|---|"]
        for l in LANGS:
            for c in (1, 4):
                x = rt["write"].get(f"{l}_c{c}")
                if not x: continue
                L.append(f"| {NAMES[l]} | {c} | {x['writes_ok']} | {x['failures']} | {r1(x['writes_per_s'])} | {f3(x['tick_cycle_ms'])} | {f3(x['undo_cycle_ms'])} | {f3(x['tick_post_ms'])} |")
        ph = rt["write"].get("phoenix_c1", {}).get("ws_join_ms")
        if ph: L += ["", f"Phoenix websocket join (LiveView mount of the todos page), 1 worker: p50 {r1(ph['p50'])} ms (n={ph['n']})."]
    L += ["", "Method: " + S["runtime_method"]]
    if rt.get("env"):
        L += ["", f"Load average at start / end: {rt['env'].get('loadavg_start')} / {rt.get('env-end', {}).get('loadavg_end')}."]
L += ["", "## Notes and caveats", ""] + [f"- {n}" for n in S["notes"]]
open(os.path.join(RES, "SUMMARY.md"), "w").write("\n".join(L) + "\n")
print("ok", os.path.join(RES, "SUMMARY.md"))
