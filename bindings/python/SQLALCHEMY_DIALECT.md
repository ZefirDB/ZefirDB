# SQLAlchemy Dialect for Zefirdb

This document describes the SQLAlchemy dialect implementation for zefirdb.

## Status: Implemented

The SQLAlchemy dialect is implemented with three dialects:
- `sqlite+zefirdb://` - Basic local database connections
- `sqlite+aiozefirdb://` - Basic local database connections for SQLAlchemy async engines

## Installation
Requires SQLAlchemy ≥ 2.0.45
```bash
pip install zefirdb[sqlalchemy] # ensures compatible version of SQLAlchemy is installed
```

## Quick Start

### Basic Local Connection

```python
from sqlalchemy import create_engine, text

# In-memory database
engine = create_engine("sqlite+zefirdb:///:memory:")

# File-based database
engine = create_engine("sqlite+zefirdb:///path/to/database.db")

with engine.connect() as conn:
    conn.execute(text("CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT)"))
    conn.execute(text("INSERT INTO users (name) VALUES ('Alice')"))
    conn.commit()

    result = conn.execute(text("SELECT * FROM users"))
    for row in result:
        print(row)
```

### Async Local Connection

```python
from sqlalchemy import text
from sqlalchemy.ext.asyncio import AsyncSession, create_async_engine

engine = create_async_engine("sqlite+aiozefirdb:///:memory:")

async with engine.begin() as conn:
    await conn.execute(text("CREATE TABLE users (id INTEGER PRIMARY KEY, name TEXT)"))
    await conn.execute(text("INSERT INTO users (name) VALUES ('Alice')"))

async with AsyncSession(engine) as session:
    result = await session.execute(text("SELECT name FROM users ORDER BY id"))
    print(result.scalars().all())

await engine.dispose()
```

### ORM Usage

```python
from sqlalchemy import create_engine, Column, Integer, String
from sqlalchemy.orm import declarative_base, Session

Base = declarative_base()

class User(Base):
    __tablename__ = "users"
    id = Column(Integer, primary_key=True)
    name = Column(String(100))

engine = create_engine("sqlite+zefirdb:///:memory:")
Base.metadata.create_all(engine)

with Session(engine) as session:
    session.add(User(name="Alice"))
    session.commit()

    users = session.query(User).all()
```

## URL Formats

### Basic Dialect (`sqlite+zefirdb://`)

```
sqlite+zefirdb:///path/to/database.db
sqlite+zefirdb:///:memory:
sqlite+zefirdb:///db.db?isolation_level=IMMEDIATE
```

Query parameters:
- `isolation_level` - Transaction isolation level: DEFERRED (default), IMMEDIATE, EXCLUSIVE, or AUTOCOMMIT (disables implicit transactions)
- `timeout` - Seconds to wait for a database locked by another connection before raising `OperationalError` (default: 5.0, like `sqlite3.connect`)
- `experimental_features` - Comma-separated feature flags

### Async Local Dialect (`sqlite+aiozefirdb://`)

```
sqlite+aiozefirdb:///path/to/database.db
sqlite+aiozefirdb:///:memory:
sqlite+aiozefirdb:///db.db?isolation_level=IMMEDIATE
```

Query parameters:
- `isolation_level` - Transaction isolation level: DEFERRED (default), IMMEDIATE, EXCLUSIVE, or AUTOCOMMIT (disables implicit transactions)
- `timeout` - Seconds to wait for a database locked by another connection before raising `OperationalError` (default: 5.0, like `sqlite3.connect`)
- `experimental_features` - Comma-separated feature flags

## Architecture

```
_ZefirDialectMixin (reflection overrides)
        │
        │   SQLiteDialect_pysqlite (SQLAlchemy built-in)
        │           │
        ├───────────┤
        │           │
        ├── ZefirDialect (sqlite+zefirdb://)
        │       ├── uses zefirdb.connect()
        │       └── pool: SingletonThreadPool (:memory:) / QueuePool (file)
        │
        └── AioZefirDialect (sqlite+aiozefirdb://)
                ├── uses zefirdb.aio.connect()
                ├── adapts zefirdb.aio to SQLAlchemy's DBAPI-shaped async contract
                └── pool: StaticPool (:memory:) / AsyncAdaptedQueuePool (file)

```

The synchronous dialect uses Python MRO: `_ZefirDialectMixin` provides PRAGMA-related overrides, `SQLiteDialect_pysqlite` provides core SQLite dialect behavior. The async dialect uses `SQLiteDialect_aiosqlite` with the same ZefirDB-specific mixin and an adapter that maps `zefirdb.aio` into SQLAlchemy's async DBAPI wrapper.

## What Zefirdb Provides

| Requirement | Status |
|-------------|--------|
| `apilevel = "2.0"` | Provided |
| `threadsafety = 1` | Provided |
| `paramstyle = "qmark"` | Provided |
| `sqlite_version` | Provided |
| `sqlite_version_info` | Provided |
| `Binary` type constructor | Provided |
| `connect()` function | Provided |
| `Connection` class | Provided |
| `Cursor` class | Provided |
| Exception hierarchy | Provided |

The `zefirdb` module exposes the full DB-API 2.0 interface including exception hierarchy (`Warning`, `Error`, `InterfaceError`, `DatabaseError`, `DataError`, `OperationalError`, `IntegrityError`, `InternalError`, `ProgrammingError`, `NotSupportedError`).

`zefirdb.aio` exposes coroutine connection and cursor APIs, but it does not expose the DB-API module metadata and exception hierarchy directly. `sqlite+aiozefirdb://` uses an internal adapter to mirror those DB-API module attributes, including `Binary`, from `zefirdb` and to provide SQLite constants such as `PARSE_DECLTYPES` and `PARSE_COLNAMES`.

## Dialect Overrides

All dialects share these overrides via `_ZefirDialectMixin` and direct method implementations:

### Class Attributes

- `supports_statement_cache = True` - Enables SQLAlchemy statement caching for performance
- `supports_native_datetime = False` - ZefirDB handles datetime as strings, not native types

### Method Overrides

- `import_dbapi()` - Returns `zefirdb` or the async adapter for `zefirdb.aio`
- `create_connect_args()` - Parses URL to connection arguments
- `on_connect()` - Returns `None` (skips REGEXP function setup that pysqlite does, since zefirdb doesn't support `create_function`)
- `get_isolation_level()` - Returns `SERIALIZABLE` (zefirdb doesn't support `PRAGMA read_uncommitted`)
- `set_isolation_level()` - No-op (isolation set at connection time via `isolation_level` param)
- `get_pool_class()` - Returns `SingletonThreadPool` for sync `:memory:`, `QueuePool` for sync file databases, `StaticPool` for async `:memory:`, and `AsyncAdaptedQueuePool` for async file databases

### Reflection Overrides (via `_ZefirDialectMixin`)

Index, unique-constraint, check-constraint, and foreign-key reflection
(`get_indexes`, `get_unique_constraints`, `get_check_constraints`,
`get_foreign_keys`, and their `get_multi_*` counterparts) are inherited from
SQLAlchemy's parent SQLite dialect — ZefirDB supports `PRAGMA index_list` /
`index_info` / `index_xinfo` / `foreign_key_list` and returns the original DDL
via `sqlite_master.sql`.

The following are overridden and return empty stubs:

- `get_temp_table_names()` / `get_temp_view_names()` - no temp database
  (`sqlite_temp_master` not supported)

## Limitations

### Native Datetime

`supports_native_datetime` is set to `False`. Datetime columns should use `String` type and store ISO format strings. SQLAlchemy's `DateTime` type will still work but values are stored/retrieved as strings.

### Async Scope

`sqlite+aiozefirdb://` supports local databases through `zefirdb.aio`.

## Entry Points

Dialects are registered via `pyproject.toml` entry points:

```toml
[project.entry-points."sqlalchemy.dialects"]
"sqlite.zefirdb" = "zefirdb.sqlalchemy:ZefirDialect"
"sqlite.aiozefirdb" = "zefirdb.sqlalchemy:AioZefirDialect"
```

## Files

- `zefirdb/sqlalchemy/__init__.py` - Module exports (`ZefirDialect`, `AioZefirDialect`)
- `zefirdb/sqlalchemy/dialect.py` - Dialect implementations, async DBAPI adapter, and `_ZefirDialectMixin`
- `tests/test_sqlalchemy.py` - Sync SQLAlchemy dialect tests
- `tests/test_sqlalchemy_async.py` - Async SQLAlchemy dialect tests

## References

- [SQLAlchemy SQLite Dialect Docs](https://docs.sqlalchemy.org/en/20/dialects/sqlite.html)
- [SQLAlchemy Dialect Creation Guide](https://github.com/sqlalchemy/sqlalchemy/blob/main/README.dialects.rst)
- [pysqlite Dialect Source](https://github.com/sqlalchemy/sqlalchemy/blob/main/lib/sqlalchemy/dialects/sqlite/pysqlite.py)
