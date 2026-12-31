<p align="center">
  <h1 align="center">ZefirDB for Python</h1>
</p>


## About

ZefirDB is pre-alpha: not for production. Packages are not published yet; build from this repository.

## Features

- **SQLite compatible:** SQLite query language and file format support ([status](https://github.com/ZefirDB/ZefirDB/blob/main/COMPAT.md)).
- **In-process**: No network overhead, runs directly in your Python process
- **Cross-platform**: Supports Linux, macOS, Windows
- **Asyncio support**: Built-in integration with asyncio to ensure queries won’t block your event loop

## Installation

```bash
uv pip install zefirdb
```

## Database driver

A minimal DB‑API 2.0 example using an in‑memory database:

```python
import zefirdb

# Standard DB-API usage
conn = zefirdb.connect(":memory:")
cur = conn.cursor()

cur.execute("CREATE TABLE users (id INTEGER PRIMARY KEY, username TEXT)")
cur.execute("INSERT INTO users VALUES (1, 'alice'), (2, 'bob')")

cur.execute("SELECT * FROM users ORDER BY id")
rows = cur.fetchall()
print(rows)  # [(1, 'alice'), (2, 'bob')]

conn.close()
```

## Database driver (asyncio)

Non-blocking access with asyncio:

```python
import asyncio
import zefirdb.aio

async def main():
    # Connect and use as an async context manager
    async with zefirdb.aio.connect(":memory:") as conn:
        # Executes multiple statements
        await conn.executescript("""
            CREATE TABLE t (id INTEGER PRIMARY KEY, name TEXT);
            INSERT INTO t(name) VALUES ('alice'), ('bob');
        """)

        # Use a cursor for parameterized queries
        cur = conn.cursor()
        await cur.execute("SELECT COUNT(*) FROM t WHERE name LIKE ?", ("a%",))
        count = (await cur.fetchone())[0]
        print(count)  # 1

        # JSON and generate_series also available
        cur = conn.cursor()
        await cur.execute("SELECT SUM(value) FROM generate_series(1, 10)")
        print((await cur.fetchone())[0])  # 55

asyncio.run(main())
```

## License

Apache-2.0 AND MIT. See [LICENSE](https://github.com/ZefirDB/ZefirDB/blob/main/LICENSE) and [LICENSE-MIT-TURSO](https://github.com/ZefirDB/ZefirDB/blob/main/LICENSE-MIT-TURSO).

## Support

- [GitHub Issues](https://github.com/ZefirDB/ZefirDB/issues)
