#!/usr/bin/env python3
"""Machine, toolchain and framework versions for the 4-way bench -> ../raw/machine.json (read-only)."""
import json, os, platform, re, subprocess, time

HERE = os.path.dirname(os.path.abspath(__file__)); RAW = os.path.join(HERE, "..", "raw")
PORTS_DIR = os.environ.get("PORTS_DIR", os.path.expanduser("~"))
sh = lambda c: subprocess.run(["bash", "-lc", c], capture_output=True, text=True).stdout.strip()
cpu = open("/proc/cpuinfo").read()
m = {
    "cpu_model": re.search(r"model name\s*:\s*(.*)", cpu).group(1),
    "cpus": os.cpu_count(),
    "threads_per_core": sh("lscpu | awk -F: '/Thread\\(s\\) per core/{gsub(/ /,\"\",$2); print $2}'"),
    "ram_gb": round(int(re.search(r"MemTotal:\s+(\d+)", open("/proc/meminfo").read()).group(1)) / 1024 / 1024, 1),
    "kernel": platform.release(),
    "os": sh(". /etc/os-release && echo $PRETTY_NAME"),
    "virtualisation": sh("systemd-detect-virt"),
    "go": sh("go version"),
    "rustc": sh("source ~/.cargo/env && rustc --version"),
    "cargo": sh("source ~/.cargo/env && cargo --version"),
    "elixir": sh("elixir --version | tail -1"),
    "otp": sh("erl -noshell -eval 'io:format(\"~s\",[erlang:system_info(otp_release)]),halt().'"),
    "node": sh("node --version"),
    "npm": sh("npm --version"),
    "framework_go": "go.laravel.com v0.2.0",
    "framework_rust": "laravel-rust v0.2.0",
    "framework_phoenix": "phoenix 1.8.17, phoenix_live_view " + (re.search(r'"phoenix_live_view": \{:hex, :phoenix_live_view, "([^"]+)"',
                          open(os.path.join(PORTS_DIR, "cockpit-phoenix/mix.lock")).read()) or [None, "?"])[1] + ", bandit",
    "framework_loco": "loco-rs " + (re.search(r'name = "loco-rs"\nversion = "([^"]+)"', open(os.path.join(PORTS_DIR, "cockpit-loco/Cargo.lock")).read()) or [None, "?"])[1],
    "date": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
    "note": "Shared VPS: production services (databases, web apps, CI runner, the four ports' own prod/dev instances) and other jobs were running; load average logged per measurement; every bench process under nice 10.",
}
for l in ("go", "rust", "phoenix", "loco"):
    m[f"{l}_port_commit"] = sh(f"git -C {PORTS_DIR}/cockpit-{l} rev-parse --short=12 origin/main")
json.dump(m, open(os.path.join(RAW, "machine.json"), "w"), indent=1)
print(json.dumps(m, indent=1))
