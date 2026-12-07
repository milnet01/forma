#!/usr/bin/env bash
# The checks CI runs, in one place. .github/workflows/ci.yml sets up each
# runner and calls one step of this script, so a local run and CI cannot drift.
#
#   scripts/local-ci.sh              every step
#   scripts/local-ci.sh --step NAME  one step: clippy, test, wasm, paths, occt
#   scripts/local-ci.sh --docs       documentation-only push: paths only
#
# Off CI it re-runs itself under quiet-machine, so the desktop stays usable,
# and builds with 4 jobs unless CARGO_BUILD_JOBS says otherwise. On CI cargo
# keeps its own default.
#
# The wasm step needs the wasm32-unknown-unknown target, node and wasm-opt
# (Binaryen); the occt step needs uv and downloads cadquery-ocp on first run.
set -Eeuo pipefail

cd "$(dirname "$0")/.."

if [[ -z ${CI:-} ]]; then
    if [[ -z ${FORMA_GATE_INNER:-} ]] && command -v quiet-machine >/dev/null 2>&1; then
        exec env FORMA_GATE_INNER=1 quiet-machine run "forma local CI" -- "$PWD/scripts/local-ci.sh" "$@"
    fi
    export CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-4}
fi

step_clippy() {
    cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
}

step_test() {
    cargo test --locked --release \
        -p forma-core -p forma-lang -p forma-cli -p forma-mcp -p forma-server -p forma-print \
        -p forma-texture \
        -- --skip test_10000_fuzzed_modeling_operations_zero_crashes_zero_nans
}

# build:wasm overwrites the tracked wasm/forma.wasm; put the original back
# afterwards, so a local run leaves the tree as it found it.
# A fresh checkout has no target/ yet; the trap restores on Ctrl-C too.
step_wasm() {
    local rc=0
    mkdir -p target
    wasm_saved=$(mktemp target/forma.wasm.XXXXXX)
    cp -p wasm/forma.wasm "$wasm_saved"
    trap 'mv -f "$wasm_saved" wasm/forma.wasm' EXIT
    { npm run build:wasm && npm test; } || rc=$?
    mv -f "$wasm_saved" wasm/forma.wasm
    trap - EXIT
    return "$rc"
}

step_paths() {
    python3 scripts/check_local_paths.py
}

step_occt() {
    cargo build --locked --release -p forma-cli
    uv run --python 3.12 --with cadquery-ocp python bench/verify_occt_step.py --suite
}

ALL=(clippy test wasm paths occt)
steps=("${ALL[@]}")
case ${1:-} in
    "") ;;
    --docs) steps=(paths) ;;
    --step)
        if [[ -z ${2:-} ]] || ! declare -F "step_$2" >/dev/null; then
            echo "local-ci: unknown step '${2:-}' (one of: ${ALL[*]})" >&2; exit 2
        fi
        steps=("$2") ;;
    *) echo "usage: $0 [--docs | --step NAME]" >&2; exit 2 ;;
esac

for s in "${steps[@]}"; do
    echo "== local-ci: $s" >&2
    "step_$s"
done
echo "== local-ci: passed (${steps[*]})" >&2
