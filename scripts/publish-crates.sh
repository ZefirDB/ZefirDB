#!/bin/sh

# Stop at the first crate that fails to publish. Without this, a failure is
# hidden: the job takes the exit status of the last command only.
set -e

cargo publish -p zefirdb_macros
cargo publish -p zefirdb_ext
cargo publish -p zefirdb_ast
cargo publish -p zefirdb_parser
cargo publish -p zefirdb-core
cargo publish -p zefirdb_sqlite
cargo publish -p zefirdb_sdk_kit_macros
cargo publish -p zefirdb_sdk_kit
cargo publish -p zefirdb
