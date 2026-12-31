# ZefirDB

ZefirDB is an embedded database engine that runs anywhere — on servers, in browsers, or on-device. It's a drop-in replacement for SQLite, rewritten in Rust for concurrent access and async I/O.

This package provides the `zefirdb` CLI — an interactive SQL shell and an MCP server for AI assistants.

## Install

ZefirDB is pre-alpha: not for production. Packages are not published yet; build from this repository.

```bash
npm install -g @zefirdb/cli
```

Or run directly without installing:

```bash
npx @zefirdb/cli
```

## Quick Start

```bash
# Start an interactive shell with an in-memory database
npx @zefirdb/cli

# Open or create a database file
npx @zefirdb/cli myapp.db

# Execute a SQL statement directly
npx @zefirdb/cli myapp.db "SELECT * FROM users;"
```

## Features Beyond SQLite

ZefirDB is a drop-in replacement for SQLite, but adds features that SQLite doesn't have:

- **Concurrent Writers** — `BEGIN CONCURRENT` allows multiple writers without blocking, powered by MVCC
- **Native Vector Search** — `vector32`/`vector64` types with distance functions (`vector_distance_cos`, `vector_distance_l2`)
- **Change Data Capture** — track row-level changes per connection with `PRAGMA capture_data_changes_conn`
- **MCP Server** — run as a [Model Context Protocol](https://modelcontextprotocol.io/) server for AI assistants (`--mcp`)
- **Built-in Extensions** — crypto, regexp, fuzzy matching, IP address functions, CSV, percentile

### Experimental Features

These features are available behind `--experimental-*` flags:

- **Materialized Views** — incrementally maintained views with automatic change tracking
- **At-Rest Encryption** — transparent database encryption (AES-GCM, AEGIS ciphers)
- **Full-Text Search** — Tantivy-powered FTS with custom index methods
- **Generated Columns** — virtual and stored computed columns
- **Triggers** — `CREATE TRIGGER` / `DROP TRIGGER`
- **Attach** — `ATTACH DATABASE` / `DETACH DATABASE`
- **Autovacuum** — automatic database compaction

Run `npx @zefirdb/cli --help` for the full list of flags.

## Examples

### Interactive Shell

```bash
npx @zefirdb/cli myapp.db
```

```
zefirdb> CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT, email TEXT);
zefirdb> INSERT INTO users VALUES (1, 'Alice', 'alice@example.com');
zefirdb> SELECT * FROM users;
┌────┬───────┬───────────────────┐
│ id │ name  │ email             │
├────┼───────┼───────────────────┤
│  1 │ Alice │ alice@example.com │
└────┴───────┴───────────────────┘
```

### One-Shot Queries

```bash
# Run a query and exit
npx @zefirdb/cli myapp.db "SELECT count(*) FROM users;"

# Pipe-friendly list output
npx @zefirdb/cli -q -m list myapp.db "SELECT * FROM users;"
```

### Embedded Database

Use ZefirDB directly as an embedded database in your Node.js application with [`zefirdb`](https://www.npmjs.com/package/zefirdb):

```javascript
import { connect } from "zefirdb";

const db = await connect("local.db");

await db.exec(`
  CREATE TABLE IF NOT EXISTS users (id INTEGER PRIMARY KEY, name TEXT, email TEXT);
`);

const insert = db.prepare("INSERT INTO users (name, email) VALUES (?, ?)");
await insert.run(["Alice", "alice@example.com"]);

const select = db.prepare("SELECT * FROM users");
console.log(await select.all());
```

### MCP Server

Start an [MCP](https://modelcontextprotocol.io/) server so AI assistants can query your databases:

```bash
npx @zefirdb/cli --mcp
```

### Shell Commands

Inside the interactive shell, use `.commands` for database operations:

| Command                    | Description                                  |
|----------------------------|----------------------------------------------|
| `.open <FILE>`             | Open a different database                    |
| `.tables`                  | List all tables                              |
| `.schema [TABLE]`          | Show table schema                            |
| `.mode <MODE>`             | Switch output mode (pretty, list, line)       |
| `.import <FILE> <TABLE>`   | Import data from a file into a table         |
| `.dump`                    | Dump the database as SQL                     |
| `.quit`                    | Exit the shell                               |

## Supported Platforms

| Platform              | Architecture |
|-----------------------|-------------|
| macOS                 | ARM64, x64  |
| Linux (glibc)         | ARM64, x64  |
| Windows               | ARM64, x64  |

## Links

- [GitHub](https://github.com/ZefirDB/ZefirDB)

## License

Apache-2.0 AND MIT. See [LICENSE](https://github.com/ZefirDB/ZefirDB/blob/main/LICENSE) and [LICENSE-MIT-TURSO](https://github.com/ZefirDB/ZefirDB/blob/main/LICENSE-MIT-TURSO).
