#!/usr/bin/env python3
"""Lines of code per category for one source tree (no tokei on the box; same rules for the 4 ports).

Usage: python3 loc.py <src-dir> <go|rust|phoenix|loco>  -> JSON on stdout
'code' = non-blank lines that are not pure comments: // /// //! /* … */ (Go, Rust, TS/TSX, JS, CSS), # (Elixir),
<!-- --> and {# #} (HTML/Tera/HEEx), and Elixir @moduledoc/@doc heredocs (the equivalent of Rust /// docs).
Categories:
  backend         .go / .rs / .ex / .exs outside tests (config/*.exs, migrations included; Phoenix LiveView ~H
                  templates live inside .ex files and count here)
  backend_tests   *_test.go, tests/, Rust #[cfg(test)] modules (from that line to the end of the file), test/*.exs
  frontend        .ts/.tsx (Inertia React pages for go/rust), .js written for the app (phoenix assets/js, loco
                  assets/static) — vendored files excluded
  frontend_tests  *.test.ts(x)
  templates       .heex files (phoenix), Tera .html views (loco), .html views of go/rust (resources/views)
  css             .css (generated palettes included in every port)
Excluded: node_modules, public/build, target, deps, _build, priv/static, vendor, .git, .agents, storage, fixtures.
"""
import json, os, re, sys

root, lang = sys.argv[1], sys.argv[2]
SKIP = {"node_modules", "target", ".git", "_build", "deps", "storage", ".agents", "vendor", "fixtures"}
cats = {}

def add(cat, lines, code):
    c = cats.setdefault(cat, {"files": 0, "lines": 0, "code": 0})
    c["files"] += 1; c["lines"] += len([l for l in lines if l.strip()]); c["code"] += code

def count_c(lines):
    code, in_block = 0, False
    for l in lines:
        s = l.strip()
        if not s: continue
        if in_block:
            if "*/" in s: in_block = False
            continue
        if s.startswith("/*"):
            in_block = "*/" not in s; continue
        if s.startswith("//"): continue
        code += 1
    return code

def count_ex(lines):
    code, in_doc = 0, False
    for l in lines:
        s = l.strip()
        if not s: continue
        if in_doc:
            if s.startswith('"""'): in_doc = False
            continue
        if re.match(r'@(module|type)?doc\s+(~[sS])?"""', s):
            in_doc = True; continue
        if s.startswith("#"): continue
        code += 1
    return code

def count_html(lines):
    code, in_block, end = 0, False, None
    for l in lines:
        s = l.strip()
        if not s: continue
        if in_block:
            if end in s: in_block = False
            continue
        for a, b in (("<!--", "-->"), ("{#", "#}"), ("<%!--", "--%>")):
            if s.startswith(a):
                if b not in s: in_block, end = True, b
                break
        else:
            code += 1
    return code

for dp, dns, fns in os.walk(root):
    rel_dp = os.path.relpath(dp, root)
    dns[:] = [x for x in dns if x not in SKIP and not (x == "build" and dp.endswith("public"))
              and not (x == "static" and rel_dp == "priv")]
    for fn in fns:
        p = os.path.join(dp, fn); rel = os.path.relpath(p, root)
        ext = os.path.splitext(fn)[1]
        try: lines = open(p, encoding="utf-8").read().splitlines()
        except (UnicodeDecodeError, OSError): continue
        if ext == ".go":
            add("backend_tests" if fn.endswith("_test.go") or rel.startswith("tests/") else "backend", lines, count_c(lines))
        elif ext == ".rs":
            if rel.startswith("tests/"):
                add("backend_tests", lines, count_c(lines)); continue
            cut = next((i for i, l in enumerate(lines) if l.strip() == "#[cfg(test)]"), len(lines))
            add("backend", lines[:cut], count_c(lines[:cut]))
            if lines[cut:]: add("backend_tests", lines[cut:], count_c(lines[cut:]))
        elif ext in (".ex", ".exs"):
            if fn == ".formatter.exs": continue
            add("backend_tests" if rel.startswith("test/") else "backend", lines, count_ex(lines))
        elif ext in (".ts", ".tsx") and not fn.endswith(".d.ts"):
            add("frontend_tests" if re.search(r"\.(test|spec)\.tsx?$", fn) else "frontend", lines, count_c(lines))
        elif ext == ".js" and lang in ("phoenix", "loco"):
            add("frontend", lines, count_c(lines))
        elif ext == ".heex" or (ext == ".html" and (rel.startswith("assets/views") or rel.startswith("resources/views"))):
            add("templates", lines, count_html(lines))
        elif ext == ".css":
            add("css", lines, count_c(lines))
print(json.dumps({"lang": lang, "root": os.path.basename(root.rstrip("/")), "categories": cats}, indent=1))
