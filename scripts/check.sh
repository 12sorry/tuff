#!/usr/bin/env bash
# Local CI gate: format, lints, tests, example plugins.
set -euo pipefail

root=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)
cd "$root"

echo "== cargo fmt --check"
cargo fmt --check

echo "== cargo clippy --workspace --all-targets -D warnings"
cargo clippy --workspace --all-targets -- -D warnings

echo "== cargo test --workspace"
cargo test --workspace

echo "== example plugins -> wasm32-unknown-unknown"
for dir in plugins/*/; do
    [ -f "${dir}Cargo.toml" ] || continue
    echo "-- ${dir}"
    (
        cd "$dir"
        cargo fmt --check
        cargo clippy --target wasm32-unknown-unknown --all-targets -- -D warnings
        cargo build --target wasm32-unknown-unknown --release
    )
done

echo "check: ok"
