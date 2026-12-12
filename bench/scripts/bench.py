#!/usr/bin/env python3
"""Runtime benchmark of the four cockpit ports on the same fictional brain.

Usage: python3 bench.py <workdir> [--duration 30] [--runs 3] [--only startup,load,write] [--apps go,rust,phoenix,loco]
<workdir> holds: go-app, rust-app, loco-app (release binaries), phoenix-rel/ (mix release), src/<app> (built frontend,
views, config), brain-master (gen_brain.py output). Results: ../raw/runtime/*.json + env.json.

Isolation: each app runs in a transient systemd scope `systemd-run --scope -p AllowedCPUs=4-5 -p CPUQuota=200%`
(same 2 CPUs, same quota) under nice 10, bound to 127.0.0.1 with the dev Access bypass, own SQLite file, own copy of
the brain. The load generator (oha) is pinned to CPUs 0-3.
Memory and CPU are summed over every process of the app's session (the BEAM release runs beam.smp plus
erl_child_setup under a shell launcher; the others are one process).
"""
import base64, http.client, json, os, re, secrets, shutil, signal, statistics as st, subprocess, sys, threading, time, urllib.parse

W = os.path.abspath(sys.argv[1])
arg = lambda k, d: sys.argv[sys.argv.index(k) + 1] if k in sys.argv else d
DURATION = int(arg("--duration", "30")); RUNS = int(arg("--runs", "3"))
ONLY = arg("--only", "startup,load,write").split(",")
HERE = os.path.dirname(os.path.abspath(__file__))
RAW = os.path.join(HERE, "..", "raw", arg("--rawdir", "runtime")); os.makedirs(RAW, exist_ok=True)
OHA = os.path.join(HERE, "..", "bin", "oha")
ALL = {"go": 4480, "rust": 4490, "phoenix": 4580, "loco": 4590}
APPS = {a: ALL[a] for a in arg("--apps", "go,rust,phoenix,loco").split(",")}
CPUS, LOADCPUS = arg("--cpus", "4-5"), arg("--loadcpus", "0-3")
CLK = os.sysconf("SC_CLK_TCK")
INERTIA = {"go", "rust"}

def save(name, data):
    with open(os.path.join(RAW, name + ".json"), "w") as f: json.dump(data, f, indent=1)

def secret(name, make):
    p = f"{W}/{name}"
    if not os.path.exists(p):
        with open(p, "w") as f: f.write(make())
        os.chmod(p, 0o600)
    return open(p).read().strip()

def env_for(app):
    port = APPS[app]
    e = {"PATH": os.environ["PATH"], "HOME": f"{W}/home-{app}", "TZ": "Europe/Paris", "LANG": "C.UTF-8",
         "BRAIN_PATH": f"{W}/brain-{app}", "BRAIN_SHOW_PRIVATE": "false", "ACCESS_DEV_BYPASS": "true",
         "ACCESS_ALLOWED_EMAILS": "bench@example.com"}
    os.makedirs(e["HOME"], exist_ok=True)
    db = f"{W}/db-{app}.sqlite"
    if app in INERTIA:
        e.update({"APP_ENV": "local", "APP_DEBUG": "false", "APP_NAME": f"Cockpit {app}", "APP_URL": f"http://127.0.0.1:{port}",
                  "APP_BASE_PATH": f"{W}/src/{app}", "SERVER_HOST": "127.0.0.1", "SERVER_PORT": str(port),
                  "LOG_CHANNEL": "stderr", "LOG_LEVEL": "warning", "SESSION_DRIVER": "database", "CACHE_STORE": "database",
                  "QUEUE_CONNECTION": "sync", "INERTIA_SSR": "false", "OTEL_SDK_DISABLED": "true"})
        if app == "rust": e["DB_CONNECTION"] = "sqlite"  # Go's config reads the driver from DATABASE_URL
        e["DATABASE_URL"] = f"sqlite:{db}" if app == "go" else f"sqlite://{db}?mode=rwc&journal_mode=wal"
        keyf = f"{W}/appkey-{app}"
        if os.path.exists(keyf): e["APP_KEY"] = open(keyf).read().strip()
    elif app == "phoenix":
        e.update({"PHX_SERVER": "true", "PORT": str(port), "PHX_HOST": "127.0.0.1", "DATABASE_PATH": db,
                  "SECRET_KEY_BASE": secret("phoenix-secret-key-base", lambda: secrets.token_urlsafe(64)),
                  "COCKPIT_BENCH_BYPASS": "1", "RELEASE_DISTRIBUTION": "none", "RELEASE_TMP": f"{W}/phx-tmp",
                  "PUSH_KEYS_FILE": f"{W}/phoenix-vapid.json"})
        os.makedirs(e["RELEASE_TMP"], exist_ok=True)
        if arg("--erl-opts", ""): e["ELIXIR_ERL_OPTIONS"] = arg("--erl-opts", "")  # BEAM sensitivity runs only
    elif app == "loco":
        e.update({"LOCO_ENV": "development", "PORT": str(port), "BINDING": "127.0.0.1", "LOG_LEVEL": "warn",
                  "DATABASE_URL": f"sqlite://{db}?mode=rwc", "PUSH_KEYS_FILE": f"{W}/loco-vapid.json"})
    return e

def cmd_for(app):
    if app == "phoenix": return [f"{W}/phoenix-rel/bin/cockpit", "start"]
    return [f"{W}/{app}-app"] + (["start"] if app == "loco" else [])

def cwd_for(app): return f"{W}/phoenix-rel" if app == "phoenix" else f"{W}/src/{app}"

def run_cli(app, *args):
    return subprocess.run([f"{W}/{app}-app", *args], cwd=cwd_for(app), env=env_for(app), capture_output=True, text=True, timeout=120)

def prepare(app):
    shutil.rmtree(f"{W}/brain-{app}", ignore_errors=True)
    subprocess.run(["cp", "-a", f"{W}/brain-master", f"{W}/brain-{app}"], check=True)
    for f in (f"{W}/db-{app}.sqlite", f"{W}/db-{app}.sqlite-wal", f"{W}/db-{app}.sqlite-shm"):
        if os.path.exists(f): os.remove(f)
    if app in INERTIA:
        keyf = f"{W}/appkey-{app}"
        if not os.path.exists(keyf):
            out = run_cli(app, "key:generate", "--show").stdout.strip().splitlines()
            key = next((l.strip() for l in out if l.strip().startswith("base64:")), None)
            assert key, f"{app}: key:generate gave no key"
            with open(keyf, "w") as f: f.write(key)
            os.chmod(keyf, 0o600)
        r = run_cli(app, "migrate", "--force")
        assert r.returncode == 0, f"{app} migrate failed: {r.stderr[-400:]}"
    # phoenix (Ecto.Migrator child) and loco (auto_migrate) migrate at boot

def get(app, path, headers=None, timeout=10):
    c = http.client.HTTPConnection("127.0.0.1", APPS[app], timeout=timeout)
    c.request("GET", path, headers=headers or {}); r = c.getresponse(); b = r.read(); c.close()
    return r, b

def start(app, tag, scope=True):
    unit = f"bench4-{app}-{tag}-{int(time.time()*1000) % 10**8}"
    log = open(f"{W}/log-run-{app}.txt", "a")
    t0 = time.perf_counter()
    wrap = (["systemd-run", "--scope", "--quiet", f"--unit={unit}", "-p", f"AllowedCPUs={CPUS}", "-p", "CPUQuota=200%",
             "nice", "-n", "10"] if scope
            else ["taskset", "-c", CPUS, "nice", "-n", "10"])  # startup timing: no D-Bus round trip of systemd-run
    p = subprocess.Popen(wrap + cmd_for(app), cwd=cwd_for(app), env=env_for(app), stdout=log, stderr=log, start_new_session=True)
    while True:
        try:
            r, _ = get(app, "/healthz", timeout=1)
            if r.status == 200: break
        except OSError: pass
        if p.poll() is not None: raise RuntimeError(f"{app} exited: see {W}/log-run-{app}.txt")
        if time.perf_counter() - t0 > 60: raise RuntimeError(f"{app} not healthy in 60 s")
        time.sleep(0.002)
    return p, (time.perf_counter() - t0) * 1000

def group(p):
    """Every live pid of the app's session (Popen pid = session leader)."""
    out = []
    for d in os.listdir("/proc"):
        if not d.isdigit(): continue
        try:
            f = open(f"/proc/{d}/stat").read().rsplit(")", 1)[1].split()
            if int(f[3]) == p.pid: out.append(int(d))  # field 6 = session id
        except (OSError, IndexError): pass
    return out or [p.pid]

def stop(p):
    try: os.killpg(p.pid, signal.SIGTERM)
    except ProcessLookupError: pass
    try: p.wait(15)
    except subprocess.TimeoutExpired:
        os.killpg(p.pid, signal.SIGKILL); p.wait(5)
    time.sleep(0.2)
    for pid in group(p):  # stragglers (BEAM children)
        try: os.kill(pid, signal.SIGKILL)
        except ProcessLookupError: pass

def mem(p):
    tot = {"vmrss_kb": 0, "vmhwm_kb": 0, "pss_kb": 0, "threads": 0, "procs": 0}
    for pid in group(p):
        try:
            s = open(f"/proc/{pid}/status").read()
            tot["vmrss_kb"] += int(re.search(r"VmRSS:\s+(\d+)", s).group(1))
            tot["vmhwm_kb"] += int(re.search(r"VmHWM:\s+(\d+)", s).group(1))
            tot["threads"] += int(re.search(r"Threads:\s+(\d+)", s).group(1))
            tot["pss_kb"] += int(re.search(r"^Pss:\s+(\d+)", open(f"/proc/{pid}/smaps_rollup").read(), re.M).group(1))
            tot["procs"] += 1
        except (OSError, AttributeError): pass
    return tot

def cpu_ticks(p):
    t = 0
    for pid in group(p):
        try:
            f = open(f"/proc/{pid}/stat").read().rsplit(")", 1)[1].split()
            t += int(f[11]) + int(f[12])  # utime + stime
        except OSError: pass
    return t

def rss_now(p):
    t = 0
    for pid in group(p):
        try: t += int(re.search(r"VmRSS:\s+(\d+)", open(f"/proc/{pid}/status").read()).group(1))
        except (OSError, AttributeError): pass
    return t

def session(app):
    """Cookie header (+ Inertia version) from one real page load (a browser would reuse them)."""
    r, body = get(app, "/")
    cookies = "; ".join(h.split(";", 1)[0] for k, h in r.getheaders() if k.lower() == "set-cookie")
    version = ""
    if app in INERTIA:
        import html as H
        m = re.search(r'<script[^>]*data-page[^>]*>(.*?)</script>', body.decode(), re.S)
        version = json.loads(H.unescape(m.group(1)))["version"] or ""
    return cookies, version

def scenarios(app, cookies, version, note):
    q = urllib.parse.quote
    base = ["-H", f"Cookie: {cookies}"] if cookies else []
    sc = {"healthz": ("/healthz", []), "todos_html": ("/", base)}
    if app in INERTIA:
        sc["todos_inertia_json"] = ("/", base + ["-H", "X-Inertia: true", "-H", f"X-Inertia-Version: {version}",
                                                 "-H", "X-Requested-With: XMLHttpRequest"])
    sc.update({"folders_html": ("/folders", base), "search_html": ("/brain/search?q=habits", base),
               "note_html": (f"/notes?path={q(note)}", base)})
    return sc

SCENARIOS = [x for x in ["healthz", "todos_html", "todos_inertia_json", "folders_html", "search_html", "note_html"]
             if x in arg("--scenarios", "healthz,todos_html,todos_inertia_json,folders_html,search_html,note_html").split(",")]
CONCS = [int(x) for x in arg("--concs", "1,16,64").split(",")]

def check(app, path, hdrs):
    h = {hdrs[i + 1].split(": ", 1)[0]: hdrs[i + 1].split(": ", 1)[1] for i in range(0, len(hdrs), 2)}
    r, b = get(app, path, h)
    return r.status, len(b)

def oha(app, path, hdrs, conc, secs):
    url = f"http://127.0.0.1:{APPS[app]}{path}"
    cmd = ["taskset", "-c", LOADCPUS, "nice", "-n", "10", OHA, "--no-tui", "--output-format", "json", "-w", "-z", f"{secs}s", "-c", str(conc), *hdrs, url]
    return json.loads(subprocess.run(cmd, capture_output=True, text=True, check=True).stdout)

def sample_peak(p, stop_ev, out):
    peak = 0
    while not stop_ev.is_set():
        peak = max(peak, rss_now(p)); stop_ev.wait(0.25)
    out["peak_vmrss_kb"] = peak

def summarize(o):
    s = o["summary"]; lat = o.get("latencyPercentiles", {})
    codes = o.get("statusCodeDistribution", {}); errs = o.get("errorDistribution", {})
    total = sum(codes.values()); ok = sum(v for k, v in codes.items() if k.startswith("2"))
    return {"rps": s["requestsPerSec"], "p50_ms": lat.get("p50", 0) * 1000, "p95_ms": lat.get("p95", 0) * 1000,
            "p99_ms": lat.get("p99", 0) * 1000, "avg_ms": s["average"] * 1000, "requests": total, "ok_2xx": ok,
            "non_2xx": total - ok, "errors": sum(v for k, v in errs.items() if "deadline" not in k), "status_codes": codes, "error_kinds": errs}

def loadavg(): return open("/proc/loadavg").read().split()[:3]

def main():
    save("env", {"date": time.strftime("%Y-%m-%dT%H:%M:%S%z"), "duration_s": DURATION, "runs": RUNS, "app_cpus": CPUS,
                 "load_cpus": LOADCPUS, "apps": APPS, "oha": subprocess.run([OHA, "--version"], capture_output=True, text=True).stdout.strip(),
                 "loadavg_start": loadavg()})
    for app in APPS: prepare(app)
    note = sorted(p for p in subprocess.run(["git", "-C", f"{W}/brain-master", "ls-files", "resources/reference"], capture_output=True, text=True).stdout.splitlines() if "Books" not in p)[0]

    if "startup" in ONLY:
        res = {app: [] for app in APPS}
        for i in range(int(arg("--startup-runs", "10"))):
            for app in APPS:
                p, ms = start(app, f"startup{i}", scope=False); time.sleep(0.3)
                m = mem(p); stop(p); res[app].append({"ms_to_first_200": ms, **m, "loadavg": loadavg()})
        for app in APPS:
            xs = [r["ms_to_first_200"] for r in res[app]]
            save(f"startup-{app}", {"runs": res[app], "median_ms": st.median(xs), "min_ms": min(xs), "max_ms": max(xs)})
            print("startup", app, round(st.median(xs), 1), flush=True)

    procs = {}
    try:
        for app in APPS:
            prepare(app)  # fresh brain + DB after the startup runs
            p, ms = start(app, "load"); procs[app] = p
        measure(procs, note)
    finally:
        for p in procs.values(): stop(p)
    save("env-end", {"loadavg_end": loadavg(), "date": time.strftime("%Y-%m-%dT%H:%M:%S%z")})

def measure(procs, note):
    time.sleep(5)
    idle = {app: mem(procs[app]) for app in APPS}
    save("idle-after-start", idle); print("idle", idle, flush=True)
    sess = {app: session(app) for app in APPS}
    order = list(APPS)

    if "load" in ONLY:
        sizes = {}
        for app in APPS:
            for name, (path, h) in scenarios(app, *sess[app], note).items():
                sizes.setdefault(name, {})[app] = check(app, path, h)
        save("response-check", sizes); print("check", sizes, flush=True)
        assert all(s == 200 for d in sizes.values() for s, _ in d.values()), sizes
        for run in range(1, RUNS + 1):
            k = (run - 1) % len(order); rot = order[k:] + order[:k]  # rotate the app order per run
            for name in SCENARIOS:
                for conc in CONCS:
                    for app in rot:
                        sc = scenarios(app, *sess[app], note)
                        if name not in sc: continue
                        path, h = sc[name]
                        oha(app, path, h, conc, 3)  # warm-up, discarded
                        p = procs[app]; ev = threading.Event(); peak = {}
                        th = threading.Thread(target=sample_peak, args=(p, ev, peak)); th.start()
                        c0, la = cpu_ticks(p), loadavg()
                        o = oha(app, path, h, conc, DURATION)
                        c1 = cpu_ticks(p); ev.set(); th.join()
                        sm = summarize(o)
                        sm.update(peak, cpu_s=(c1 - c0) / CLK, cpu_ms_per_1k_req=(c1 - c0) / CLK * 1000 / max(sm["requests"], 1) * 1000,
                                  loadavg_before=la, loadavg_after=loadavg(), app=app, scenario=name, concurrency=conc, run=run)
                        save(f"load-{app}-{name}-c{conc}-r{run}", sm)
                        print(f"r{run} {name} c{conc} {app}: {sm['rps']:.0f} rps p50 {sm['p50_ms']:.2f} p99 {sm['p99_ms']:.2f} non2xx {sm['non_2xx']} err {sm['errors']} peak {sm['peak_vmrss_kb']} cpu/1k {sm['cpu_ms_per_1k_req']:.0f}ms la {la[0]}", flush=True)
        time.sleep(10)
        save("idle-after-load", {app: mem(procs[app]) for app in APPS})
        time.sleep(50)
        save("idle-60s-after-load", {app: mem(procs[app]) for app in APPS})

    if "write" in ONLY:
        import write_bench
        for conc in (1, 4):
            for app in APPS:
                p = procs[app]; c0 = cpu_ticks(p); la = loadavg()
                r = write_bench.run(app, APPS[app], f"{W}/brain-{app}", conc, iterations=int(arg("--write-iter", "60")))
                r["cpu_s"] = (cpu_ticks(p) - c0) / CLK; r["loadavg_before"] = la
                save(f"write-{app}-c{conc}", r)
                print("write", app, conc, {k: v for k, v in r.items() if k not in ("samples", "fail_samples")}, flush=True)
        save("idle-after-write", {app: mem(procs[app]) for app in APPS})


if __name__ == "__main__":
    sys.path.insert(0, HERE)
    main()
