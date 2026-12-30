# ZefirDB

ZefirDB is an in-process SQL database engine written in Rust. It starts as a fork of
[Turso](https://github.com/tursodatabase/turso), a rewrite of SQLite, and is maintained by
iikno (Grupo iikno).

Website: <https://zefirdb.org>

## Status

Pre-alpha. **Do not use it in production.**

- The engine reads and writes SQLite database files.
- The `.zfdb` file format described in [project.md](project.md) is **not implemented yet**.
- No packages are published. Build from source.
- Some persisted identifiers still carry the upstream name, such as the header of encrypted
  databases. They change when the file format is redesigned.

## Build

You need the Rust toolchain named in [rust-toolchain.toml](rust-toolchain.toml). On Windows,
build from a shell that has the MSVC build tools.

```sh
cargo build -p zefirdb-cli --bin zefirdb
cargo run -p zefirdb-cli --bin zefirdb -- database.db
```

## Test

```sh
cargo test -p zefirdb-core --lib --all-features
cargo test -p zefirdb_parser --lib
cargo test -p core_tester --test integration_tests

# .sqltest files
cargo build -p sqltest-sqlite
cd sqlite/conformance
cargo run -p sqltest-sqlite -- run sqlite-sqltests --backend rust --snapshot-filter __never__
cargo run -p sqltest-sqlite -- run zefirdb-sqltests ../../testing/shared-sqltests --backend rust --snapshot-filter __never__
```

On Windows, some integration tests need IOCP: add `--features win_iocp`.
[CONTRIBUTING.md](CONTRIBUTING.md) describes the other test suites.

## Layout

| Path | Content |
|------|---------|
| `crates/zefirdb-core` | Engine: planner, execution, MVCC, WAL, storage |
| `crates/zefirdb-cli` | The `zefirdb` shell |
| `sqlite/` | SQL parser, SQLite dialect and conformance tests |
| `bindings/` | Rust, C, Go, Java, JavaScript, Python and Tcl bindings |
| `sdk-kit/` | C ABI shared by the language bindings |
| `extensions/` | SQL extensions |
| `testing/`, `tests/` | Simulators, fuzzers and integration tests |
| `perf/`, `benches/` | Benchmarks |
| `docs/` | Documentation |

## License and origin

New code and the distribution as a whole are under the [Apache License 2.0](LICENSE),
Copyright (c) 2026 iikno (Grupo iikno) and ZefirDB Contributors.

ZefirDB derives from Turso, upstream commit `747ca8e1070a703dcc189258d8da7cf7746a065f`.
The inherited code is under the MIT license: see [LICENSE-MIT-TURSO](LICENSE-MIT-TURSO).
Third-party notices are in [NOTICE.md](NOTICE.md).
