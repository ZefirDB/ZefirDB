#!/usr/bin/env bash
# Builds the dependencies of all jobs that restore the "sqltest" cache entry.
set -euo pipefail

make -C sqlite/conformance build-zefirdb
make -C sqlite/conformance build-runner
make -C sqlite/conformance build-runner SQLTEST_RUNNER_DEBUG=1
