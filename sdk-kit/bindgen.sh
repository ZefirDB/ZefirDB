#!/usr/bin/env sh

set -xe

# Use --no-layout-tests to avoid hardcoded size assertions that fail on different architectures
# The struct layouts are correct, just the compile-time assertions are architecture-specific
bindgen zefirdb.h -o src/bindings.rs \
    --with-derive-default \
    --no-layout-tests \
    --allowlist-type "zefirdb_.*_t" \
    --allowlist-function "zefirdb_.*" \
    --rustified-enum "zefirdb_type_t" \
    --rustified-enum "zefirdb_tracing_level_t" \
    --rustified-enum "zefirdb_status_code_t"
