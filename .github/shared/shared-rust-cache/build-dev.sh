#!/usr/bin/env bash
# Builds the dependencies of all jobs that restore the "dev" cache entry. Cargo
# builds a dependency again when a job turns on other features of it. Thus each
# command here is a build that one of the jobs runs.
set -euo pipefail

# build-native
cargo build --locked --all-features
cargo test --no-run --locked --workspace --all-features --exclude memory-benchmark
cargo test --no-run --locked --all-features -p zefirdb-core -p core_tester
cargo test --no-run --locked
# run-long-fuzz-tests
cargo test --no-run --locked -p zefirdb-core -p core_tester
# test-cli
cargo build --locked
# integrity-corruption-tests, run-fuzz-tests, conn-raw-api-tests
cargo test --no-run --locked -p core_tester
cargo test --no-run --locked -p zefirdb-core --features conn_raw_api
# Elle
cargo build --locked -p zefirdb_whopper
