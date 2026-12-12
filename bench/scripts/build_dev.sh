#!/usr/bin/env bash
# Dev-loop incremental build (debug/dev profile, what `go build` / `cargo build` / `mix compile` do on a dev box), after
# build.sh has run (deps already downloaded). Same 3 CPUs, 3 jobs, nice 10, same kind of edit as build.sh (one public
# item appended to the todos handler / LiveView). Run with: bash build_dev.sh <go|rust|phoenix|loco> <workdir>;
# writes ../raw/build-dev-<lang>.txt
set -euo pipefail
lang=$1; work=$2
here=$(cd "$(dirname "$0")" && pwd)
OUT=${OUT:-$here/../raw/build-dev-$lang.txt}
src=$work/src/$lang
: >"$OUT"
rec() { echo "$1=$2" | tee -a "$OUT"; }
t() {
	local key=$1; shift
	local tf; tf=$(mktemp)
	/usr/bin/time -f '%e %M' -o "$tf" "$@" >"$work/log-dev-$lang-$key.txt" 2>&1
	read -r secs kb <"$tf"; rm -f "$tf"
	rec "${key}_wall_s" "$secs"; rec "${key}_peak_rss_kb" "$kb"
}
PIN=(taskset -c 3-5 nice -n 10)
rec date "$(date -Is)"
rec loadavg_before "$(cut -d' ' -f1-3 /proc/loadavg | tr ' ' '/')"
cd "$src"
case "$lang" in
go)
	export GOCACHE=$work/gocache GOFLAGS=-p=3 CGO_ENABLED=0
	f=handlers/todos/todos.go; build=(go build -o "$work/go-app-dev" .)
	edit() { printf '\n// BenchDev%s forces a real recompile + relink.\nvar BenchDev%s = "dev %s"\n' "$1" "$1" "$1" >>"$f"; }
	;;
rust | loco)
	source "$HOME/.cargo/env"
	export CARGO_TARGET_DIR=$work/$lang-target CARGO_BUILD_BUILD_DIR=$work/$lang-build CARGO_BUILD_JOBS=3
	if [ "$lang" = rust ]; then f=src/http/handlers/todos.rs; else f=src/controllers/todos.rs; fi
	build=(cargo build --locked)
	edit() { printf '\n#[allow(dead_code)]\npub const BENCH_DEV_%s: &str = "dev %s";\n' "$1" "$1" >>"$f"; }
	;;
phoenix)
	export MIX_ENV=dev
	f=lib/cockpit_web/live/todos_live.ex; build=(mix compile)
	edit() { python3 "$here/append_ex_fun.py" "$f" "$1" bench_dev; }
	;;
esac
cp "$f" "$work/dev-edit.orig"; trap 'cp "$work/dev-edit.orig" "$src/$f"' EXIT
t first_debug_build "${PIN[@]}" "${build[@]}"
for i in 1 2 3; do edit "$i"; t "incr_debug_$i" "${PIN[@]}" "${build[@]}"; done
rec loadavg_after "$(cut -d' ' -f1-3 /proc/loadavg | tr ' ' '/')"
