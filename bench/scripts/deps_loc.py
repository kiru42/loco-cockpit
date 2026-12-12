#!/usr/bin/env python3
"""Dependency counts + LOC of the 4 ports, from clean `git archive origin/main` copies (read-only on the repos).

Usage: python3 deps_loc.py <workdir> [release-dir-of-phoenix]
Writes ../raw/deps-<lang>.json and ../raw/loc-<lang>.json.
"""
import json, os, re, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__)); RAW = os.path.join(HERE, "..", "raw")
W = sys.argv[1]; CLEAN = os.path.join(W, "clean")
PORTS_DIR = os.environ.get("PORTS_DIR", os.path.expanduser("~"))  # where the cockpit-<lang> clones live
REPOS = {l: os.path.join(PORTS_DIR, f"cockpit-{l}") for l in ("go", "rust", "phoenix", "loco")}
sh = lambda cmd, cwd=None: subprocess.run(cmd, cwd=cwd, capture_output=True, text=True, shell=isinstance(cmd, str),
                                          env={**os.environ, "CARGO_TARGET_DIR": os.path.join(W, "meta-target")}).stdout

for lang, repo in REPOS.items():
    d = os.path.join(CLEAN, lang)
    if not os.path.isdir(d):
        os.makedirs(d); subprocess.run(f"git -C {repo} archive origin/main | tar -x -C {d}", shell=True, check=True)
    loc = json.loads(sh(["python3", os.path.join(HERE, "loc.py"), d, lang]))
    loc["commit"] = sh(["git", "-C", repo, "rev-parse", "--short=12", "origin/main"]).strip()
    json.dump(loc, open(os.path.join(RAW, f"loc-{lang}.json"), "w"), indent=1)
    dep = {"commit": loc["commit"]}
    if lang == "go":
        gomod = open(os.path.join(d, "go.mod")).read()
        reqs = re.findall(r"^\s+(\S+) v\S+( // indirect)?$", gomod, re.M)
        dep["direct"] = sum(1 for _, ind in reqs if not ind); dep["indirect_in_go_mod"] = sum(1 for _, ind in reqs if ind)
        dep["lock_packages"] = len(sh("go list -m all", d).splitlines()) - 1
        mods = set(sh("CGO_ENABLED=0 go list -deps -f '{{if .Module}}{{.Module.Path}}{{end}}' .", d).split())
        main_mod = re.search(r"^module (\S+)", gomod, re.M).group(1)
        dep["in_artifact"] = len(mods - {main_mod}) if mods else None
        dep["in_artifact_note"] = "modules linked into the binary (go list -deps), main module excluded"
    elif lang in ("rust", "loco"):
        toml = open(os.path.join(d, "Cargo.toml")).read()
        sect = lambda name: (re.search(rf"^\[{re.escape(name)}\]\n(.*?)(?=^\[|\Z)", toml, re.M | re.S) or [None, ""])[1]
        dep["direct"] = len(re.findall(r"^[A-Za-z0-9_-]+\s*=", sect("dependencies"), re.M))
        dep["direct_dev"] = len(re.findall(r"^[A-Za-z0-9_-]+\s*=", sect("dev-dependencies"), re.M))
        dep["lock_packages"] = open(os.path.join(d, "Cargo.lock")).read().count("[[package]]")
        tree = sh(["bash", "-c", "source ~/.cargo/env && cargo tree --offline --locked -e normal --prefix none --target x86_64-unknown-linux-gnu"], d)
        names = {l.split(" (")[0].strip() for l in tree.splitlines() if l.strip()}
        dep["in_artifact"] = len(names) - 1 if names else None
        dep["in_artifact_note"] = "crates in `cargo tree -e normal` for linux (workspace crates excluded: own package)"
    elif lang == "phoenix":
        mixexs = open(os.path.join(d, "mix.exs")).read()
        block = re.search(r"defp deps do\s*\[(.*?)\]\s*end", mixexs, re.S).group(1)
        entries = re.findall(r"\{:(\w+),([^}]*)\}", block)
        dep["direct"] = len(entries)
        dep["direct_prod"] = sum(1 for _, rest in entries if "only:" not in rest or ":prod" in rest)
        lock = open(os.path.join(d, "mix.lock")).read()
        dep["lock_packages"] = len(re.findall(r'^\s+"[\w]+":', lock, re.M))
        rel = sys.argv[2] if len(sys.argv) > 2 else os.path.join(W, "phoenix-rel")
        if os.path.isdir(os.path.join(rel, "lib")):
            libs = {x.rsplit("-", 1)[0] for x in os.listdir(os.path.join(rel, "lib"))}
            locked = set(re.findall(r'^\s+"(\w+)":', lock, re.M))
            dep["in_artifact"] = len(libs & locked)
            dep["otp_apps_in_release"] = len(libs - locked - {"cockpit"})
            dep["in_artifact_note"] = "hex packages shipped in the release lib/ (OTP apps such as crypto, ssl counted apart)"
    if lang in ("go", "rust"):
        pj = json.load(open(os.path.join(d, "package.json")))
        pl = json.load(open(os.path.join(d, "package-lock.json")))
        dep["npm"] = {"direct": len(pj.get("dependencies", {})), "dev": len(pj.get("devDependencies", {})),
                      "lock_packages": len([k for k in pl.get("packages", {}) if k])}
    json.dump(dep, open(os.path.join(RAW, f"deps-{lang}.json"), "w"), indent=1)
    print(lang, {k: v for k, v in dep.items() if "note" not in k}, {k: v["code"] for k, v in loc["categories"].items()})
