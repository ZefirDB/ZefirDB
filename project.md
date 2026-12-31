# ZefirDB — Master Project Specification

## 1. Project Identity, Origin & Scope
- **Name:** ZefirDB (`https://zefirdb.org`).
- **Maintainer & Ownership:** iikno (Grupo iikno)
- **License:** Apache-2.0 (`Copyright (c) 2026 iikno (Grupo iikno) and ZefirDB Contributors`) for all new code and overall distribution. Preserve upstream Turso MIT attribution in `LICENSE-MIT-TURSO` and inherited files.
- **Origin:** Independent hard fork of `tursodatabase/turso` (MIT-licensed Rust core). Strip all Turso Cloud, libSQL remote-sync, SaaS telemetry, and upstream brand references. LocalPath: `D:\Repos\turso`
- **Fork Policy:** Import the upstream source tree only, without its commit history or a remote to it. Record the exact upstream commit hash in the import commit. All later changes originate in this repository. Remove the upstream Postgres frontend (`postgres/`); PostgreSQL-style operators belong to ZefirDB's own dialect.
- **Artifacts:** CLI binary `zefirdb`, primary single-file database format `.zfdb` (auxiliary files: `.zfdb-wal`; `.zfdb-log` with MVCC; `.zfdb-shm` with multi-process access), and unified package name `zefirdb` across ecosystems. The engine recognizes a database by its magic bytes; the `.zfdb` extension is a convention.
- **Repository Scope:** Core Rust engine, `.zfdb` storage format, SQL engine, SQLite `.db` migration CLI, multi-language SDKs, deterministic simulators, benchmarks, and CI. The marketing website and docs live in a separate repository (`D:\Repos\ZefirDBWeb`) and must not be duplicated here, but must be updated the website if needed with here changes.
- **Language:** All source code, identifiers, comments, commits, tests, and documentation must be in English.

## 2. Target Cargo Workspace Architecture
Before altering the core pager or file format, write the independent SQLite `.db` reader in `crates/compat-sqlite-reader` (read-only). The inherited reader is too coupled to the engine to extract. Target workspace layout:

- `crates/zefirdb-core`: SQL parser, cost-based planner, strict type system, execution engine, optimistic MVCC, WAL/CDC, `.zfdb` pager, compression, and encryption.
- `crates/zefirdb-vfs`: Cross-platform async I/O abstraction with zero OS leakage into `zefirdb-core`.
- `crates/zefirdb-blobs`: Internal out-of-line Blob Extents Arena inside `.zfdb` (chunked streaming I/O, BLAKE3 deduplication, ref-counting, `vacuum` reclamation).
- `crates/compat-sqlite-reader`: Small, synchronous, read-only SQLite `.db` reader with no dependency on `zefirdb-core`, used exclusively by the migration tool. It reads UTF-8 and UTF-16 databases, `WITHOUT ROWID` tables, auto-vacuum files, overflow pages, and a pending `-wal`. It rejects encrypted files and files with a hot rollback journal.
- `crates/zefirdb-migrate`: Offline batch migration engine (`.db` -> `.zfdb`) with schema inspection, type inference, and integrity verification.
- `crates/zefirdb-cli`: `zefirdb` binary supporting `shell`, `migrate`, `inspect`, `vacuum`, and `bench`.
- `crates/zefirdb-c`: Stable C ABI (`zefirdb.h`) with explicit memory-ownership rules.
- `crates/zefirdb-uniffi`: UniFFI layer generating native Swift (iOS), Kotlin (Android), and Python bindings.
- `crates/zefirdb-wasm`: WebAssembly target with Origin Private File System (OPFS) persistence and JS/TS bindings.
- `testing/simulator` & `testing/concurrent-simulator`: Deterministic Simulation Testing (DST) for power-loss recovery, partial writes, and concurrent MVCC fuzzing.

## 3. Single-File `.zfdb` Binary Format & Security
All structured tables, indexes, and large binary files live inside a single portable `.zfdb` file. The engine opens only `.zfdb` files and returns a clear error for a SQLite `.db` file:

- **Page 0 Header (4096 bytes):** `ZFDB\x00\x00\x01\x00` magic bytes, semantic binary format version (see **Format Version**), configurable page size (`4096`–`65536`), feature bitmask (encryption, compression codec, CDC, strict mode, MVCC), crypto parameters (cipher ID, Argon2id salt/cost, wrapped master key), B+Tree system catalog root, Blob Arena root, checkpoint LSN, and BLAKE3 header checksum (keyed BLAKE3 in encrypted databases). It keeps the schema version, `user_version`, `application_id`, freelist, and auto-vacuum fields inherited from SQLite. Text is always UTF-8.
- **Page 0 Layout:** Page 0 is one full page. The header uses its first 4096 bytes and the rest is zero. The system catalog root is page 1, which is a normal page. The default page size is 4096. Page 0 is written through the WAL like any other page, and the WAL holds a copy of the crypto parameters so that recovery works when the header is torn.
- **Format Version:** Versions `0.x` have no compatibility guarantee, and the engine rejects any `0.x` version other than its own. Version `1.0` is frozen just before the first public release.
- **Page Trailer:** Every page stores its LSN (8 bytes) in reserved bytes. Unencrypted pages add an XXH3 checksum (8 bytes). Encrypted pages add a random nonce (24 bytes) and the authentication tag (16 bytes) instead.
- **Storage Base:** Keep the inherited B+Tree and fixed-size pages, and add the `ZFDB` header, system catalog, and Blob Arena on top. `.zfdb` files are not readable by SQLite.
- **Out-of-Line Blob Extents (Large/Complex Files):** Payloads `<= 16 KiB` are stored inline; payloads `> 16 KiB` are split into 64 KiB chunks inside the `.zfdb` Blob Arena. Table rows store only a compact ~64-byte Blob Descriptor (`blob_id`, `total_size`, `mime_type`, `content_hash`, `codec`, `extent_list_ptr`). Identical chunks are deduplicated via BLAKE3 hashes and reference counting. Encrypted databases use keyed BLAKE3, with a key derived from the master key, for every stored content hash, so hashes do not reveal known files; `zefirdb vacuum` reclaims unreferenced extents. All SDKs expose bounded-memory async streaming handles (`open_blob_reader` / `open_blob_writer`).
- **Transparent Compression:** v1 compresses Blob Arena chunks only, using **Zstd** (default) or **LZ4**. B+Tree page compression is deferred because fixed-size pages save no space without a page-mapping table; its feature bit is reserved in the header. Compression automatically bypasses incompressible payloads (e.g., JPEG, MP4, ZIP).
- **Authenticated Encryption at Rest:** Built-in per-page/chunk encryption using **XChaCha20-Poly1305** (fast on mobile ARM without AES-NI). A cipher ID is reserved for an AES-256 cipher with 24-byte nonces, which waits for a stable, trusted implementation. A random master key encrypts the data. The header stores it wrapped by a key that comes from a passphrase via **Argon2id** (default 64 MiB, 3 iterations, 4 lanes, with an upper limit on open) or by a raw 256-bit key. Raw keys from OS keychains (Windows DPAPI, iOS Keychain, Android Keystore) are supported directly; the keychain integration belongs to the SDKs. Every page/chunk binds `(page_id, lsn)` as Associated Data (AAD) to prevent page-swapping attacks. The LSN is stored in each page's reserved bytes so it is available before decryption. **Known limits:** replacing a page, or the whole file, with an older authentic version is not detected. Truncating the WAL at a transaction boundary is not detected.
- **Encryption Coverage:** Encryption covers pages, WAL frames, the MVCC log, and temporary files. WAL frame headers (page number, commit mark) are authenticated. Temporary files use a random key that exists only in memory. The header is readable but authenticated. `.zfdb-shm` holds only coordination metadata and is not encrypted.
- **Key Input:** The API accepts a passphrase or 32 bytes, the CLI uses a prompt or `--key-file`, and SQL uses `ATTACH ... KEY ?`. A key is never part of a URI. Changing the passphrase rewrites only the header, so an old copy of the file still opens with the old passphrase. Encrypting, decrypting, or rotating the master key creates a new copy through `VACUUM INTO`.

## 4. Concurrency & Cross-Platform Async I/O
- **MVCC & WAL:** Optimistic snapshot isolation with `BEGIN CONCURRENT` eliminates SQLite's global single-writer lock. WAL frames embed monotonic LSNs from a global 64-bit counter that never resets. A feature bit is reserved for Logical Change Log (CDC) delta metadata, which must be defined before format `1.0` is frozen, so that future online/incremental sync does not break it. MVCC is opt-in until a later milestone changes the default.
- **Platform Async VFS Backends:**
  - **Windows (Tier-1):** `IOCP` (Windows 10+) and `IoRing` (Windows 11+) with proper Windows file locking and UTF-16 path handling.
  - **iOS / macOS (Tier-1):** Darwin `kqueue` + async dispatch compliant with iOS app sandbox and background suspension rules.
  - **Android / Linux (Tier-1):** `io_uring` with automatic fallback to `epoll`/threadpool on older kernels, compliant with Android scoped storage.
  - **Browser (WASM):** OPFS `SyncAccessHandle` inside Web Workers.
  - **Testing:** Deterministic in-memory VFS capable of injecting crashes, partial writes, and I/O reordering.

## 5. SQL Dialect & Complete v1 Data Type Catalog
- **Dialect:** SQLite-familiar core extended with PostgreSQL ergonomics (`->`, `->>`, `@>`, `&&`, `RETURNING`, `BEGIN CONCURRENT`).
- **Typing:** **Strict typing by default** on all new tables. Legacy SQLite dynamic affinity is opt-in per table via `WITH (legacy_affinity = true)` for migrated legacy data.
- **Native v1 Types (canonical binary codecs & indexing):**
  1. Primitives: `INT64`, `FLOAT64`, `BOOLEAN`, `TEXT` (with full-text search).
  2. `JSONB`: Binary tree representation with fast key lookup, path extraction, containment (`@>`), `jsonb_set`, and GIN-style path indexes.
  3. `UUID`: 16-byte raw binary with built-in `uuid_v4()` and time-sortable `uuid_v7()`.
  4. `DECIMAL(p, s)`: 128-bit exact scaled integer arithmetic (no IEEE-754 rounding drift).
  5. `DATE` / `TIME` / `TIMESTAMPTZ`: Microsecond UTC `i64` with timezone support and ISO-8601 parsing.
  6. `ARRAY` (`T[]`): Typed binary arrays with `@>`, `&&`, and `unnest`.
  7. `ENUM`: Schema-validated compact `u16`/`u32` catalog ordinals.
  8. `VECTOR(N)`: Packed `f32`/`f16`/`i8` buffers with cosine, L2, and dot-product distance plus native HNSW/ANN indexing.
  9. `FILE` / `BLOB`: Streaming large-file storage with MIME metadata and BLAKE3 deduplication.
  10. `GEO` / `POINT` (spatial/R-Tree index, `ST_Distance`) and `INET` / `CIDR` (IPv4/IPv6 with subnet operators `<<`, `>>`).

## 6. SQLite `.db` Migration CLI (`zefirdb migrate`)
- **Command:** `zefirdb migrate <input.db> <output.zfdb> [--plan] [--infer-types] [--verify]`
- **Behavior:** Streams tables, indexes, views, triggers, and blobs from SQLite `.db` files in bounded memory using `crates/compat-sqlite-reader`.
- **Smart Type Inference (`--infer-types`):** Optionally inspects data (`--plan` for dry-run) and upgrades valid JSON `TEXT` columns to `JSONB`, UUID strings to `UUID`, ISO-8601 timestamps to `TIMESTAMPTZ`, and oversized `BLOB` columns to out-of-line `FILE` extents.
- **Verification (`--verify`):** Validates row counts and per-table BLAKE3 content hashes post-migration and writes `migration_report.json`.

## 7. Multi-Language SDKs & Delivery Waves
- **Wave 1 (Core, Web & Mobile):** Rust (`zefirdb`), frozen C ABI (`zefirdb-c` / `zefirdb.h`), JS/TS (Node/Bun/Deno via N-API), Browser WASM (`@zefirdb/wasm` / `zefirdb`), and **UniFFI**-generated native **Swift (iOS XCFramework)**, **Kotlin (Android AAR)**, and **Python** wheels.
- **Wave 2 (Backend Ecosystems):** **Go** (`zefirdb-go` with `database/sql` + native blob/async API), **.NET** (`ZefirDB` NuGet via P/Invoke with `DbConnection` + async `Stream`), and **Java** (`zefirdb-java` Maven via FFM API / JNI + JDBC) built over `zefirdb-c`.

## 8. Engineering Standards & Verification Gates
- **Safety:** Confine new `unsafe` to `zefirdb-c` and `zefirdb-vfs`. Inherited `unsafe` in `zefirdb-core` may stay; any addition there needs a written justification. Every `unsafe` block requires a `// SAFETY:` comment. Never use `.unwrap()` or `.expect()` in library crates; return structured `ZefirError` variants. Never roll custom cryptographic primitives.
- **CI & Quality Gates:** Every phase and module must pass `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, cross-target compilation checks (Linux, Windows, macOS, `wasm32-unknown-unknown`), and deterministic simulation (`testing/simulator` and `testing/concurrent-simulator`) with encrypted, compressed, multi-writer `.zfdb` workloads.
- **Performance:** Each pull request of milestone 2 reports benchmarks from before and after the change. No threshold blocks the merge.
- **Workflow:** One branch and one pull request per milestone, or per part when section 9 divides a milestone. Only the maintainer merges into `main`. CI uses GitHub-hosted runners.

## 9. Milestones
1. Clean fork: rebranded, without Cloud, sync, telemetry, or Postgres code, with CI passing.
2. Storage, in three parts:
   - 2a. Independent SQLite reader.
   - 2b. `.zfdb` format. Removes the inherited encryption, so there is no encryption until 2c.
   - 2c. Encryption, which stops being experimental when the simulator passes with power loss on encrypted databases.
3. Strict typing and the v1 types, except HNSW and GEO.
4. Blob Arena and chunk compression.
5. `zefirdb migrate`.
6. Wave 1 SDKs.
7. HNSW and GEO.
8. Wave 2 SDKs.
