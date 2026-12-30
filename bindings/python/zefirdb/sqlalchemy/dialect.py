"""SQLAlchemy dialects for zefirdb.

This module provides SQLAlchemy dialects:
- ZefirDialect: Basic local database connections (sqlite+zefirdb://)
- AioZefirDialect: Basic local asyncio connections (sqlite+aiozefirdb://)
"""

from __future__ import annotations

import logging
import warnings
from typing import TYPE_CHECKING, Any, Dict, List

from sqlalchemy import pool
from sqlalchemy.connectors.asyncio import (
    AsyncAdapt_dbapi_connection,
    AsyncAdapt_dbapi_module,
)
from sqlalchemy.dialects.sqlite.aiosqlite import SQLiteDialect_aiosqlite
from sqlalchemy.dialects.sqlite.pysqlite import SQLiteDialect_pysqlite
from sqlalchemy.engine import URL
from sqlalchemy.util.concurrency import await_only

if TYPE_CHECKING:
    from sqlalchemy.engine.interfaces import ConnectArgsType
    from sqlalchemy.pool import Pool

logger = logging.getLogger(__name__)


class _ZefirDialectMixin:
    """
    Mixin providing ZefirDB-specific overrides for SQLAlchemy dialect.
    The methods below override the parent where the underlying
    capability differs in zefirdb:
    - sqlite_temp_master (temp tables/views) is not supported
    - create_function (used by pysqlite's REGEXP setup) is not supported
    - isolation level is set at connect time, not via PRAGMA
    """

    def get_temp_table_names(self, connection, **kw) -> List[str]:
        """Return temporary table names.

        ZefirDB doesn't currently support sqlite_temp_master, so we return an empty list.
        """
        logger.debug("sqlite_temp_master not supported; temp table reflection unavailable")
        return []

    def get_temp_view_names(self, connection, **kw) -> List[str]:
        """Return temporary view names.

        ZefirDB doesn't currently support sqlite_temp_master, so we return an empty list.
        """
        logger.debug("sqlite_temp_master not supported; temp view reflection unavailable")
        return []

    def on_connect(self):
        """Skip pysqlite's REGEXP function setup (zefirdb doesn't support create_function)."""
        return None

    def get_isolation_level(self, dbapi_connection):
        """ZefirDB doesn't support PRAGMA read_uncommitted; always report SERIALIZABLE."""
        return "SERIALIZABLE"

    def set_isolation_level(self, dbapi_connection, level):
        """No-op: zefirdb sets isolation at connect time via the isolation_level parameter."""
        logger.debug("set_isolation_level(%r) ignored; isolation is set at connect time", level)


class ZefirDialect(_ZefirDialectMixin, SQLiteDialect_pysqlite):
    """
    SQLAlchemy dialect for zefirdb local database connections.

    This dialect uses zefirdb.connect() for local SQLite-compatible databases.

    Usage:
        from sqlalchemy import create_engine

        # File-based database
        engine = create_engine("sqlite+zefirdb:///path/to/database.db")

        # In-memory database
        engine = create_engine("sqlite+zefirdb:///:memory:")

        # With options
        engine = create_engine(
            "sqlite+zefirdb:///db.db",
            connect_args={"isolation_level": "IMMEDIATE"}
        )
    """

    name = "sqlite"
    driver = "zefirdb"

    # Enable statement caching for better performance
    supports_statement_cache = True
    # Disable native_datetime since zefirdb handles datetime differently
    supports_native_datetime = False

    @classmethod
    def import_dbapi(cls):
        """Import the zefirdb module as DBAPI."""
        import zefirdb

        return zefirdb

    def create_connect_args(self, url: URL) -> ConnectArgsType:
        """
        Create connection arguments from SQLAlchemy URL.

        The URL format is:
            sqlite+zefirdb:///path/to/database.db

        Query parameters supported:
            - isolation_level: Transaction isolation level
            - timeout: Seconds to wait for a locked database (default: 5.0)
            - experimental_features: Comma-separated feature flags
        """
        opts = url.translate_connect_args()

        # 'database' key becomes the positional argument
        database = opts.pop("database", ":memory:")

        # Remove unsupported URL components
        opts.pop("username", None)
        opts.pop("password", None)
        opts.pop("host", None)
        opts.pop("port", None)

        # Extract query parameters
        query_params = dict(url.query)

        kwargs: Dict[str, Any] = {}

        # Handle isolation_level
        isolation_level = query_params.pop("isolation_level", None)
        if isolation_level:
            if isolation_level.upper() == "AUTOCOMMIT":
                kwargs["isolation_level"] = None
            else:
                kwargs["isolation_level"] = isolation_level

        # Handle timeout (busy timeout in seconds, as in sqlite3.connect)
        timeout = query_params.pop("timeout", None)
        if timeout is not None:
            kwargs["timeout"] = float(timeout)

        # Handle experimental_features
        experimental_features = query_params.pop("experimental_features", None)
        if experimental_features:
            kwargs["experimental_features"] = experimental_features

        return ([database], kwargs)

    def get_pool_class(self, url: URL) -> type[Pool]:
        """Return the connection pool class."""
        if url.database == ":memory:":
            return pool.SingletonThreadPool
        return pool.QueuePool


class AsyncAdapt_zefirdb_dbapi(AsyncAdapt_dbapi_module):
    """Bridge zefirdb.aio (coroutine API) to SQLAlchemy's DBAPI-shaped async adapter contract.

    SQLAlchemy's async engine still drives execution through DBAPI-style
    connection/cursor semantics internally. zefirdb.aio exposes awaitable
    operations, so we provide this adapter layer to map zefirdb.aio connections
    into SQLAlchemy's AsyncAdapt_dbapi_connection while exposing DBAPI module
    attributes/exceptions (paramstyle, Error hierarchy, sqlite version info).
    """

    def __init__(self, zefirdb_aio_module, zefirdb_module):
        # Match SQLAlchemy 2.0.x adapter style (same approach as aiosqlite).
        self.zefirdb_aio = zefirdb_aio_module
        self.zefirdb = zefirdb_module
        self.paramstyle = "qmark"
        self._init_dbapi_attributes()
        self.has_stop = False

    def _init_dbapi_attributes(self) -> None:
        """Populate DBAPI-shaped module attributes expected by SQLAlchemy.

        zefirdb.aio focuses on coroutine connection APIs and does not expose the
        full DBAPI module surface directly. We mirror DBAPI exceptions/metadata
        from zefirdb (sync module) here so SQLAlchemy sees the expected interface.

        Current support shape:
        - zefirdb.aio exposes async connection/cursor APIs (e.g. connect()).
        - zefirdb.aio does not expose DBAPI module attributes/exceptions like
          apilevel/paramstyle/sqlite_version/Error hierarchy.
        - zefirdb (sync module) exposes that DBAPI metadata and exceptions.
        """
        for name in (
            "Error",
            "InterfaceError",
            "DatabaseError",
            "DataError",
            "OperationalError",
            "IntegrityError",
            "InternalError",
            "ProgrammingError",
            "Warning",
            "NotSupportedError",
            "apilevel",
            "threadsafety",
            "sqlite_version",
            "sqlite_version_info",
            "Binary",
        ):
            setattr(self, name, getattr(self.zefirdb, name))

        # Preserve sqlite constants expected by SQLite dialect helpers.
        import sqlite3

        for name in ("PARSE_COLNAMES", "PARSE_DECLTYPES"):
            setattr(self, name, getattr(sqlite3, name))

    def connect(self, *arg: Any, **kw: Any) -> AsyncAdapt_dbapi_connection:
        creator_fn = kw.pop("async_creator_fn", None)

        if creator_fn:
            connection = creator_fn(*arg, **kw)
        else:
            connection = self.zefirdb_aio.connect(*arg, **kw)

        return AsyncAdapt_dbapi_connection(self, await_only(connection))


class AioZefirDialect(_ZefirDialectMixin, SQLiteDialect_aiosqlite):
    """
    SQLAlchemy asyncio dialect for zefirdb local database connections.

    Naming:
        SQLAlchemy URLs use dialect+driver://. The driver is named
        "aiozefirdb" to mirror SQLAlchemy's built-in "sqlite+aiosqlite://"
        naming. The "aio" prefix identifies the asyncio driver.

    Async model:
        Like aiosqlite, zefirdb.aio exposes an asyncio interface by running the
        underlying blocking local connection on a worker thread. This integrates
        with event loops and avoids blocking application code, but it is not
        engine-level async I/O and should not be treated as a query performance
        optimization.

    References:
        SQLAlchemy aiosqlite dialect:
        https://github.com/sqlalchemy/sqlalchemy/blob/main/lib/sqlalchemy/dialects/sqlite/aiosqlite.py
        aiozefirdb worker-thread implementation:
        zefirdb/lib_aio.py and zefirdb/worker.py.

    Usage:
        from sqlalchemy.ext.asyncio import create_async_engine
        engine = create_async_engine("sqlite+aiozefirdb:///:memory:")
    """

    name = "sqlite"
    driver = "aiozefirdb"

    # Enable statement caching for better performance
    supports_statement_cache = True
    # Disable native_datetime since zefirdb handles datetime differently
    supports_native_datetime = False

    @classmethod
    def import_dbapi(cls):
        """Import zefirdb.aio as async DBAPI with SQLAlchemy adapter."""
        import zefirdb
        import zefirdb.aio

        return AsyncAdapt_zefirdb_dbapi(zefirdb.aio, zefirdb)

    def create_connect_args(self, url: URL) -> ConnectArgsType:
        """
        Create connection arguments from SQLAlchemy URL.

        The URL format is:
            sqlite+aiozefirdb:///path/to/database.db

        Query parameters supported:
            - isolation_level: Transaction isolation level
            - timeout: Seconds to wait for a locked database (default: 5.0)
            - experimental_features: Comma-separated feature flags
        """
        opts = url.translate_connect_args()

        # 'database' key becomes the positional argument
        database = opts.pop("database", ":memory:")

        # Remove unsupported URL components
        opts.pop("username", None)
        opts.pop("password", None)
        opts.pop("host", None)
        opts.pop("port", None)

        # Extract query parameters
        query_params = dict(url.query)

        kwargs: Dict[str, Any] = {}

        # Handle isolation_level
        isolation_level = query_params.pop("isolation_level", None)
        if isolation_level:
            if isolation_level.upper() == "AUTOCOMMIT":
                kwargs["isolation_level"] = None
            else:
                kwargs["isolation_level"] = isolation_level

        # Handle timeout (busy timeout in seconds, as in sqlite3.connect)
        timeout = query_params.pop("timeout", None)
        if timeout is not None:
            kwargs["timeout"] = float(timeout)

        # Handle experimental_features
        experimental_features = query_params.pop("experimental_features", None)
        if experimental_features:
            kwargs["experimental_features"] = experimental_features

        return ([database], kwargs)

    @classmethod
    def get_pool_class(cls, url: URL) -> type[pool.Pool]:
        """Match SQLAlchemy async SQLite pool behavior."""
        if cls._is_url_file_db(url):
            return pool.AsyncAdaptedQueuePool
        return pool.StaticPool

    def do_terminate(self, dbapi_connection):
        dbapi_connection.close()
