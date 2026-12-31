# Changelog

## [Unreleased]

### Fork

- ZefirDB starts from [Turso](https://github.com/tursodatabase/turso) at commit
  `747ca8e1070a703dcc189258d8da7cf7746a065f`, imported without its history.

### Removed

- The Postgres frontend.
- Remote sync and the serverless client.
- The .NET and React Native bindings.
- The Aristo annotations and their verification service. The annotation texts remain as comments.

### Changed

- Renamed the project, crates, packages, binary (`zefirdb`), C API, environment variables and
  internal table names to ZefirDB.
- The multi-process WAL sidecar file is now `.zshm`.
- The engine crate is in `crates/zefirdb-core` and the CLI in `crates/zefirdb-cli`.
- The version is 0.1.0. The license is Apache-2.0 AND MIT.
- The Go driver loads the library named by `ZEFIRDB_GO_LIBRARY`. No native libraries are bundled.
