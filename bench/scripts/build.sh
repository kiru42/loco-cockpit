#!/usr/bin/env bash
# Build benchmarks: cold release build, incremental release build after editing one handler, cold test build,
# test-suite wall time, artefact sizes, build-cache sizes. Run with: bash build.sh <go|rust|phoenix|loco> <workdir>
# All toolchains are pinned to the same 3 CPUs (taskset -c 3-5) with 3 parallel jobs (go -p 3, CARGO_BUILD_JOBS=3,
# 3 BEAM schedulers via the affinity mask) and nice 10, so the VPS (shared with prod) stays responsive. Compile caches
# are private to <workdir> (GOCACHE / CARGO_TARGET_DIR + CARGO_BUILD_BUILD_DIR / Mix _build); downloaded sources
# (GOMODCACHE, ~/.cargo/registry, Mix deps/ + ~/.hex, the tailwind/esbuild binaries) are already present:
# "cold" = compile everything from source, no network.
# Frontend/asset build is timed apart (npm run build for go/rust, mix assets.deploy for phoenix; loco has none).
# Writes key=value lines to $OUT (default ../raw/build-<lang>-<RUN>.txt).
set -euo pipefail
lang=$1; work=$2
here=$(cd "$(dirname "$0")" && pwd)
OUT=${OUT:-$here/../raw/build-$lang-${RUN:-1}.txt}
src=$work/src/$lang
: >"$OUT"
rec() { echo "$1=$2" | tee -a "$OUT"; }
# t <key> <cmd...> : wall seconds + peak RSS (KB) of the command tree's largest process
t() {
	local key=$1; shift
	local tf; tf=$(mktemp)
	/usr/bin/time -f '%e %M' -o "$tf" "$@" >"$work/log-$lang-$key.txt" 2>&1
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
	rm -rf "$GOCACHE"; mkdir -p "$GOCACHE"
	rec go_version "$(go version | cut -d' ' -f3)"
	t frontend_build "${PIN[@]}" npm run build
	t cold_release "${PIN[@]}" go build -trimpath -ldflags "-s -w" -o "$work/go-app" .
	rec binary_shipped_bytes "$(stat -c %s "$work/go-app")"
	"${PIN[@]}" go build -trimpath -o "$work/go-app-unstripped" .
	rec binary_unstripped_bytes "$(stat -c %s "$work/go-app-unstripped")"
	rec runtime_files_bytes "$(du -sb public/build resources/views 2>/dev/null | awk '{s+=$1} END {print s}')"
	rec cache_after_release_bytes "$(du -sb "$GOCACHE" | cut -f1)"
	f=handlers/todos/todos.go; cp "$f" "$work/todos.go.orig"; trap 'cp "$work/todos.go.orig" "$src/handlers/todos/todos.go"' EXIT
	for i in 1 2 3; do
		printf '\n// BenchEdit%s forces a real recompile + relink (a comment alone can hit the cache).\nvar BenchEdit%s = "edit %s"\n' $i $i $i >>"$f"
		t "incr_release_$i" "${PIN[@]}" go build -trimpath -ldflags "-s -w" -o "$work/go-app" .
	done
	t cold_test_build "${PIN[@]}" go test -count=1 -run XXX_NONE ./...
	for i in 1 2 3; do t "test_run_$i" "${PIN[@]}" go test -count=1 ./...; done
	rec cache_total_bytes "$(du -sb "$GOCACHE" | cut -f1)"
	;;
rust | loco)
	source "$HOME/.cargo/env"
	export CARGO_TARGET_DIR=$work/$lang-target CARGO_BUILD_BUILD_DIR=$work/$lang-build CARGO_BUILD_JOBS=3
	rm -rf "$CARGO_TARGET_DIR" "$CARGO_BUILD_BUILD_DIR"
	rec rustc_version "$(rustc --version | cut -d' ' -f2)"
	if [ "$lang" = rust ]; then
		t frontend_build "${PIN[@]}" npm run build
		binname=cockpit-rust; f=src/http/handlers/todos.rs
		runtime_dirs="public resources/views"
	else
		binname=cockpit-loco; f=src/controllers/todos.rs
		runtime_dirs="assets config"
	fi
	t cold_release "${PIN[@]}" cargo build --release --locked
	bin=$CARGO_TARGET_DIR/release/$binname
	rec binary_shipped_bytes "$(stat -c %s "$bin")"
	cp "$bin" "$work/$lang-app"; strip -o "$work/$lang-app-stripped" "$bin"
	rec binary_stripped_bytes "$(stat -c %s "$work/$lang-app-stripped")"
	# shellcheck disable=SC2086
	rec runtime_files_bytes "$(du -sb $runtime_dirs | awk '{s+=$1} END {print s}')"
	rec cache_after_release_bytes "$(du -sb "$CARGO_TARGET_DIR" "$CARGO_BUILD_BUILD_DIR" | awk '{s+=$1} END {print s}')"
	cp "$f" "$work/$lang-edit.orig"; trap 'cp "$work/$lang-edit.orig" "$src/$f"' EXIT
	for i in 1 2 3; do
		printf '\n#[allow(dead_code)]\npub const BENCH_EDIT_%s: &str = "edit %s";\n' $i $i >>"$f"
		t "incr_release_$i" "${PIN[@]}" cargo build --release --locked
	done
	cp "$bin" "$work/$lang-app"
	t cold_test_build "${PIN[@]}" cargo test --locked --no-run
	for i in 1 2 3; do t "test_run_$i" "${PIN[@]}" cargo test --locked; done
	rec cache_total_bytes "$(du -sb "$CARGO_TARGET_DIR" "$CARGO_BUILD_BUILD_DIR" | awk '{s+=$1} END {print s}')"
	;;
phoenix)
	rec elixir_version "$(elixir --short-version 2>/dev/null || elixir --version | tail -1)"
	rec otp_version "$(erl -noshell -eval 'io:format("~s",[erlang:system_info(otp_release)]),halt().')"
	# keep the downloaded tailwind/esbuild binaries, drop every compiled artefact
	mkdir -p "$work/phx-tools"; cp -a _build/esbuild-linux-x64 _build/tailwind-linux-x64-* "$work/phx-tools/" 2>/dev/null || true
	rm -rf _build priv/static/assets priv/static/cache_manifest.json; mkdir -p _build; cp -a "$work/phx-tools/." _build/
	rel=$work/phoenix-rel; rm -rf "$rel"
	export MIX_ENV=prod
	t cold_compile "${PIN[@]}" mix compile
	t frontend_build "${PIN[@]}" mix assets.deploy
	t release_assemble "${PIN[@]}" mix release --overwrite --quiet --path "$rel"
	rec release_dir_bytes "$(du -sb "$rel" | cut -f1)"
	rec release_erts_bytes "$(du -sb "$rel"/erts-* | cut -f1)"
	rec cache_after_release_bytes "$(du -sb _build/prod | cut -f1)"
	f=lib/cockpit_web/live/todos_live.ex; cp "$f" "$work/phoenix-edit.orig"; trap 'cp "$work/phoenix-edit.orig" "$src/$f"' EXIT
	for i in 1 2 3; do
		python3 "$here/append_ex_fun.py" "$f" "$i"
		t "incr_release_$i" "${PIN[@]}" sh -c "mix compile && mix release --overwrite --quiet --path '$rel'"
	done
	export MIX_ENV=test
	t cold_test_build "${PIN[@]}" mix compile
	for i in 1 2 3; do t "test_run_$i" "${PIN[@]}" mix test; done
	unset MIX_ENV
	rec cache_total_bytes "$(du -sb _build/prod _build/test | awk '{s+=$1} END {print s}')"
	;;
esac
rec loadavg_after "$(cut -d' ' -f1-3 /proc/loadavg | tr ' ' '/')"
