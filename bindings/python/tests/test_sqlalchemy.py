"""Tests for the SQLAlchemy dialect."""

import importlib
import sys
import threading
import types

import pytest

# Skip all tests if SQLAlchemy is not installed
sqlalchemy = pytest.importorskip("sqlalchemy")

from sqlalchemy import Column, Integer, LargeBinary, MetaData, String, Table, create_engine, select, text  # noqa: E402
from sqlalchemy.engine import URL  # noqa: E402
from sqlalchemy.orm import Session, declarative_base  # noqa: E402
from zefirdb.sqlalchemy import ZefirDialect  # noqa: E402


class TestSQLAlchemyVersionGuard:
    """The dialects require SQLAlchemy >= 2.0.45 and must fail with a clear error on older versions."""

    @pytest.mark.parametrize(
        ("version", "asyncio_module_layout"),
        [
            # 1.4: sqlalchemy.connectors.asyncio does not exist at all
            ("1.4.54", "absent"),
            # 2.0.41: the module exists but does not export AsyncAdapt_dbapi_module
            ("2.0.41", "missing-name"),
            # 2.0.44: imports work, but SQLite reflection of multiple CHECK
            # constraints is broken upstream (fixed in 2.0.45)
            ("2.0.44", "intact"),
        ],
    )
    def test_old_sqlalchemy_raises_clear_import_error(self, monkeypatch, version, asyncio_module_layout):
        """Importing zefirdb.sqlalchemy under SQLAlchemy < 2.0.45 must raise the
        version-guard ImportError, not an error about SQLAlchemy internals.
        Floors verified empirically: AsyncAdapt_dbapi_module first shipped in
        2.0.42, multi-CHECK reflection was fixed in 2.0.45. Each parametrized
        case mirrors its release's actual module layout."""
        monkeypatch.setattr(sqlalchemy, "__version__", version)
        if asyncio_module_layout == "absent":
            # None in sys.modules makes importing the module raise ImportError
            monkeypatch.setitem(sys.modules, "sqlalchemy.connectors.asyncio", None)
        elif asyncio_module_layout == "missing-name":
            empty_module = types.ModuleType("sqlalchemy.connectors.asyncio")
            monkeypatch.setitem(sys.modules, "sqlalchemy.connectors.asyncio", empty_module)
        monkeypatch.delitem(sys.modules, "zefirdb.sqlalchemy", raising=False)
        monkeypatch.delitem(sys.modules, "zefirdb.sqlalchemy.dialect", raising=False)

        with pytest.raises(ImportError, match=r"SQLAlchemy >= 2\.0\.45"):
            importlib.import_module("zefirdb.sqlalchemy")


class TestZefirDialectImport:
    """Test ZefirDialect module imports."""

    def test_import_dbapi(self):
        """Test that import_dbapi returns zefirdb module."""
        dbapi = ZefirDialect.import_dbapi()
        assert hasattr(dbapi, "connect")
        assert hasattr(dbapi, "Connection")
        assert hasattr(dbapi, "Cursor")
        assert dbapi.apilevel == "2.0"

    def test_dialect_attributes(self):
        """Test dialect class attributes."""
        assert ZefirDialect.name == "sqlite"
        assert ZefirDialect.driver == "zefirdb"


class TestZefirDialectURLParsing:
    """Test URL parsing for basic ZefirDialect."""

    def test_memory_database(self):
        """Test in-memory database URL."""
        dialect = ZefirDialect()
        url = URL.create("sqlite+zefirdb", database=":memory:")

        args, kwargs = dialect.create_connect_args(url)

        assert args == [":memory:"]
        assert kwargs == {}

    def test_file_database(self):
        """Test file-based database URL."""
        dialect = ZefirDialect()
        url = URL.create("sqlite+zefirdb", database="/path/to/db.db")

        args, kwargs = dialect.create_connect_args(url)

        assert args == ["/path/to/db.db"]

    def test_isolation_level_param(self):
        """Test isolation_level query parameter."""
        dialect = ZefirDialect()
        url = URL.create(
            "sqlite+zefirdb", database="test.db", query={"isolation_level": "IMMEDIATE"}
        )

        args, kwargs = dialect.create_connect_args(url)

        assert args == ["test.db"]
        assert kwargs["isolation_level"] == "IMMEDIATE"

    def test_autocommit_isolation_level(self):
        """Test AUTOCOMMIT isolation level converts to None."""
        dialect = ZefirDialect()
        url = URL.create(
            "sqlite+zefirdb", database="test.db", query={"isolation_level": "AUTOCOMMIT"}
        )

        args, kwargs = dialect.create_connect_args(url)

        assert kwargs["isolation_level"] is None

    def test_timeout_param(self):
        """Test timeout query parameter is passed to zefirdb.connect as seconds."""
        dialect = ZefirDialect()
        url = URL.create("sqlite+zefirdb", database="test.db", query={"timeout": "2.5"})

        args, kwargs = dialect.create_connect_args(url)

        assert kwargs["timeout"] == 2.5


class TestPoolClass:
    """Test connection pool class selection."""

    def test_memory_uses_singleton_pool(self):
        """Test that :memory: databases use SingletonThreadPool."""
        from sqlalchemy import pool

        dialect = ZefirDialect()
        url = URL.create("sqlite+zefirdb", database=":memory:")

        pool_class = dialect.get_pool_class(url)

        assert pool_class is pool.SingletonThreadPool

    def test_file_uses_queue_pool(self):
        """Test that file databases use QueuePool."""
        from sqlalchemy import pool

        dialect = ZefirDialect()
        url = URL.create("sqlite+zefirdb", database="test.db")

        pool_class = dialect.get_pool_class(url)

        assert pool_class is pool.QueuePool


class TestBasicDialectIntegration:
    """Integration tests for the basic ZefirDialect."""

    def test_basic_crud(self):
        """Test basic CRUD operations through SQLAlchemy."""
        engine = create_engine("sqlite+zefirdb:///:memory:")

        with engine.connect() as conn:
            conn.execute(text("CREATE TABLE test (id INTEGER, name TEXT)"))
            conn.execute(text("INSERT INTO test VALUES (1, 'alice')"))
            conn.commit()

            result = conn.execute(text("SELECT * FROM test"))
            rows = result.fetchall()

            assert rows == [(1, "alice")]

    def test_large_binary_round_trip(self):
        """LargeBinary values are bound through the DB-API Binary constructor."""
        table = Table("blobs", MetaData(), Column("id", Integer, primary_key=True), Column("data", LargeBinary))
        engine = create_engine("sqlite+zefirdb:///:memory:")

        with engine.begin() as conn:
            table.create(conn)
            conn.execute(table.insert(), {"id": 1, "data": b"\x00\x01\xff"})

        with engine.connect() as conn:
            assert conn.execute(select(table.c.data)).scalar() == b"\x00\x01\xff"

    def test_orm_usage(self):
        """Test ORM usage with basic dialect."""
        Base = declarative_base()

        class Item(Base):
            __tablename__ = "items"
            id = Column(Integer, primary_key=True)
            name = Column(String(100))

        engine = create_engine("sqlite+zefirdb:///:memory:")
        Base.metadata.create_all(engine)

        with Session(engine) as session:
            session.add(Item(name="Widget"))
            session.commit()

            items = session.query(Item).all()
            assert len(items) == 1
            assert items[0].name == "Widget"

    def test_pandas_to_sql(self):
        """Test Pandas DataFrame.to_sql() with if_exists='replace'."""
        pd = pytest.importorskip("pandas")

        df = pd.DataFrame({
            "id": [1, 2, 3],
            "name": ["Alice", "Bob", "Charlie"],
        })

        engine = create_engine("sqlite+zefirdb:///:memory:")

        with engine.connect() as conn:
            # First insert
            df.to_sql("test_table", conn, if_exists="replace", index=False)

            # Verify
            result = pd.read_sql("SELECT * FROM test_table", conn)
            assert len(result) == 3

            # Replace (this tests table reflection which was failing)
            df.to_sql("test_table", conn, if_exists="replace", index=False)

            # Verify again
            result = pd.read_sql("SELECT * FROM test_table", conn)
            assert len(result) == 3

    def test_threads_writing_to_one_file_database(self, tmp_path):
        """Threads writing through one engine wait for each other's write locks."""
        engine = create_engine(f"sqlite+zefirdb:///{tmp_path / 'threads.db'}")
        with engine.begin() as conn:
            conn.execute(text("CREATE TABLE test (thread INTEGER, n INTEGER)"))

        errors = []

        def write(thread_id):
            try:
                for n in range(20):
                    with engine.begin() as conn:
                        conn.execute(text("INSERT INTO test VALUES (:t, :n)"), {"t": thread_id, "n": n})
            except Exception as exc:  # noqa: BLE001
                errors.append(exc)

        threads = [threading.Thread(target=write, args=(i,)) for i in range(10)]
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()

        assert errors == []
        with engine.connect() as conn:
            assert conn.execute(text("SELECT count(*) FROM test")).scalar() == 200

    def test_reflection_on_simple_table(self):
        """Reflection on a table with no FKs, indexes, or UNIQUE clauses
        returns empty for each — and never raises."""
        engine = create_engine("sqlite+zefirdb:///:memory:")

        with engine.connect() as conn:
            conn.execute(text("CREATE TABLE test (id INTEGER PRIMARY KEY, name TEXT)"))
            conn.commit()

            from sqlalchemy import inspect
            inspector = inspect(engine)

            assert inspector.get_foreign_keys("test") == []
            assert inspector.get_indexes("test") == []
            assert inspector.get_unique_constraints("test") == []
            assert inspector.get_check_constraints("test") == []


# ── Phase 1: Missing Unit Tests ──────────────────────────────────


class TestZefirDialectMixin:
    """Test the reflection surface after _ZefirDialectMixin overrides.

    Index, unique-constraint, check-constraint, and foreign-key reflection is
    delegated to SQLAlchemy's parent SQLite dialect (ZefirDB supports `PRAGMA
    index_list`, `index_info`, `index_xinfo`, `foreign_key_list`, and returns
    full DDL via `sqlite_master.sql`).

    Temp-table reflection still returns empty stubs because
    `sqlite_temp_master` is not implemented in ZefirDB.
    """

    @pytest.fixture
    def engine(self):
        return create_engine("sqlite+zefirdb:///:memory:")

    @pytest.fixture
    def inspector(self, engine):
        from sqlalchemy import inspect

        with engine.connect() as conn:
            conn.execute(text("CREATE TABLE alpha (id INTEGER PRIMARY KEY, name TEXT)"))
            conn.execute(
                text(
                    "CREATE TABLE beta (id INTEGER PRIMARY KEY, val REAL, "
                    "alpha_id INTEGER REFERENCES alpha(id))"
                )
            )
            conn.commit()

        return inspect(engine)

    def test_get_table_names_works(self, inspector):
        """inspector.get_table_names() returns the created tables."""
        tables = inspector.get_table_names()
        assert "alpha" in tables
        assert "beta" in tables

    def test_get_columns_works(self, inspector):
        """inspector.get_columns() returns column info."""
        cols = inspector.get_columns("alpha")
        col_names = [c["name"] for c in cols]
        assert "id" in col_names
        assert "name" in col_names

    # ── Foreign keys: reflected via PRAGMA foreign_key_list ──────────

    def test_get_foreign_keys_reflects_constraint(self, inspector):
        """A REFERENCES clause is reflected with constrained/referred columns."""
        fks = inspector.get_foreign_keys("beta")
        assert len(fks) == 1
        fk = fks[0]
        assert fk["constrained_columns"] == ["alpha_id"]
        assert fk["referred_table"] == "alpha"
        assert fk["referred_columns"] == ["id"]

    def test_get_foreign_keys_empty_without_fks(self, inspector):
        """A table with no foreign keys reflects an empty list."""
        assert inspector.get_foreign_keys("alpha") == []

    def test_get_multi_foreign_keys_reflects_constraints(self, inspector):
        """get_multi_foreign_keys returns per-table FK lists, not empty stubs."""
        result = inspector.get_multi_foreign_keys(filter_names=["alpha", "beta"])
        assert result[(None, "alpha")] == []
        beta_fks = result[(None, "beta")]
        assert len(beta_fks) == 1
        assert beta_fks[0]["constrained_columns"] == ["alpha_id"]
        assert beta_fks[0]["referred_table"] == "alpha"

    # ── Indexes ──────────────────────────────────────────────────────

    def test_get_indexes_user_index(self):
        """A user-created index is reflected with name, columns, unique flag."""
        engine = create_engine("sqlite+zefirdb:///:memory:")
        with engine.connect() as conn:
            conn.execute(text("CREATE TABLE t (a INTEGER, b TEXT)"))
            conn.execute(text("CREATE INDEX i_a ON t(a)"))
            conn.commit()

        from sqlalchemy import inspect

        indexes = inspect(engine).get_indexes("t")

        assert len(indexes) == 1
        assert indexes[0]["name"] == "i_a"
        assert indexes[0]["column_names"] == ["a"]
        assert not indexes[0]["unique"]

    def test_get_indexes_filters_unique_autoindex(self):
        """`get_indexes` hides `sqlite_autoindex_*`; that constraint surfaces
        in `get_unique_constraints` instead."""
        engine = create_engine("sqlite+zefirdb:///:memory:")
        with engine.connect() as conn:
            conn.execute(text("CREATE TABLE t (a INTEGER UNIQUE, b TEXT)"))
            conn.commit()

        from sqlalchemy import inspect

        insp = inspect(engine)

        assert insp.get_indexes("t") == []

        ucs = insp.get_unique_constraints("t")
        assert len(ucs) == 1
        assert ucs[0]["column_names"] == ["a"]

    def test_get_indexes_unique_index(self):
        """`CREATE UNIQUE INDEX` reflects with `unique=True`."""
        engine = create_engine("sqlite+zefirdb:///:memory:")
        with engine.connect() as conn:
            conn.execute(text("CREATE TABLE t (a INTEGER, b TEXT)"))
            conn.execute(text("CREATE UNIQUE INDEX i_u ON t(a)"))
            conn.commit()

        from sqlalchemy import inspect

        indexes = inspect(engine).get_indexes("t")

        assert len(indexes) == 1
        assert indexes[0]["name"] == "i_u"
        assert indexes[0]["unique"]

    # ── Unique constraints ───────────────────────────────────────────

    def test_get_unique_constraints_named_table_level(self):
        """Named table-level UNIQUE: `sqlite_master.sql` regex extracts name."""
        engine = create_engine("sqlite+zefirdb:///:memory:")
        with engine.connect() as conn:
            conn.execute(text(
                "CREATE TABLE t (a INTEGER, b INTEGER, "
                "CONSTRAINT uq_ab UNIQUE (a, b))"
            ))
            conn.commit()

        from sqlalchemy import inspect

        ucs = inspect(engine).get_unique_constraints("t")

        assert len(ucs) == 1
        assert ucs[0]["name"] == "uq_ab"
        assert ucs[0]["column_names"] == ["a", "b"]

    # ── Check constraints ────────────────────────────────────────────

    def test_get_check_constraints_inline(self):
        """Inline column CHECK is reflected with its sqltext."""
        engine = create_engine("sqlite+zefirdb:///:memory:")
        with engine.connect() as conn:
            conn.execute(text("CREATE TABLE t (c INTEGER CHECK (c > 0))"))
            conn.commit()

        from sqlalchemy import inspect

        cks = inspect(engine).get_check_constraints("t")

        assert len(cks) == 1
        assert "c > 0" in cks[0]["sqltext"]

    def test_get_check_constraints_named_and_table_level(self):
        """Named CHECK and unnamed table-level CHECK both reflect."""
        engine = create_engine("sqlite+zefirdb:///:memory:")
        with engine.connect() as conn:
            conn.execute(text(
                "CREATE TABLE t ("
                "a INTEGER, b INTEGER, "
                "CONSTRAINT ck_t CHECK (a > 0), "
                "CHECK (a > b)"
                ")"
            ))
            conn.commit()

        from sqlalchemy import inspect

        cks = inspect(engine).get_check_constraints("t")

        assert len(cks) == 2
        named = [c for c in cks if c.get("name") == "ck_t"]
        assert len(named) == 1
        assert "a > 0" in named[0]["sqltext"]
        assert any("a > b" in c["sqltext"] for c in cks)

    # ── Multi-table reflection ──────────────────────────────────────

    def test_get_multi_indexes_shape(self):
        """Multi-reflection returns a dict keyed by (schema, table_name)."""
        from sqlalchemy import inspect

        engine = create_engine("sqlite+zefirdb:///:memory:")
        with engine.connect() as conn:
            conn.execute(text("CREATE TABLE t1 (a INTEGER, b TEXT)"))
            conn.execute(text("CREATE TABLE t2 (a INTEGER, b TEXT)"))
            conn.execute(text("CREATE INDEX i_t1_a ON t1(a)"))
            conn.execute(text("CREATE INDEX i_t2_b ON t2(b)"))
            conn.commit()

        result = inspect(engine).get_multi_indexes(filter_names=["t1", "t2"])

        assert (None, "t1") in result
        assert (None, "t2") in result
        assert [i["name"] for i in result[(None, "t1")]] == ["i_t1_a"]
        assert [i["name"] for i in result[(None, "t2")]] == ["i_t2_b"]

    def test_get_multi_unique_and_check_shape(self):
        """Multi-reflection of unique + check constraints across two tables."""
        from sqlalchemy import inspect

        engine = create_engine("sqlite+zefirdb:///:memory:")
        with engine.connect() as conn:
            conn.execute(text(
                "CREATE TABLE t1 (a INTEGER, b INTEGER, "
                "CONSTRAINT uq_t1 UNIQUE (a, b))"
            ))
            conn.execute(text("CREATE TABLE t2 (c INTEGER CHECK (c > 0))"))
            conn.commit()

        insp = inspect(engine)
        ucs = insp.get_multi_unique_constraints(filter_names=["t1", "t2"])
        cks = insp.get_multi_check_constraints(filter_names=["t1", "t2"])

        assert (None, "t1") in ucs
        t1_ucs = ucs[(None, "t1")]
        assert len(t1_ucs) == 1
        assert t1_ucs[0]["name"] == "uq_t1"

        assert (None, "t2") in cks
        t2_cks = cks[(None, "t2")]
        assert len(t2_cks) == 1
        assert "c > 0" in t2_cks[0]["sqltext"]


class TestZefirDialectMethods:
    """Test ZefirDialect methods not covered by integration tests."""

    def test_on_connect_returns_none(self):
        """on_connect returns None — skips REGEXP setup."""
        dialect = ZefirDialect()
        assert dialect.on_connect() is None

    def test_get_isolation_level_returns_serializable(self):
        """get_isolation_level returns SERIALIZABLE."""
        dialect = ZefirDialect()
        assert dialect.get_isolation_level(None) == "SERIALIZABLE"

    def test_set_isolation_level_is_noop(self):
        """set_isolation_level doesn't raise for any value."""
        dialect = ZefirDialect()
        dialect.set_isolation_level(None, "SERIALIZABLE")
        dialect.set_isolation_level(None, "READ UNCOMMITTED")
        # No assertion needed — just verify no exception

    def test_supports_statement_cache(self):
        """Statement caching is enabled."""
        assert ZefirDialect.supports_statement_cache is True

    def test_supports_native_datetime_false(self):
        """Native datetime is disabled (zefirdb handles datetime differently)."""
        assert ZefirDialect.supports_native_datetime is False

    def test_experimental_features_param(self):
        """experimental_features query parameter is passed through."""
        dialect = ZefirDialect()
        url = URL.create(
            "sqlite+zefirdb", database="test.db", query={"experimental_features": "feat1,feat2"}
        )
        args, kwargs = dialect.create_connect_args(url)
        assert kwargs["experimental_features"] == "feat1,feat2"

    def test_default_database_memory(self):
        """URL with no database defaults to :memory:."""
        dialect = ZefirDialect()
        url = URL.create("sqlite+zefirdb")
        args, kwargs = dialect.create_connect_args(url)
        assert args == [":memory:"]


class TestDBAPI2ModuleAttributes:
    """Test DB-API 2.0 module-level attributes for both modules."""

    def test_zefirdb_module_attributes(self):
        """zefirdb module has all required DB-API 2.0 attributes."""
        import zefirdb

        assert zefirdb.apilevel == "2.0"
        assert zefirdb.paramstyle == "qmark"
        assert zefirdb.threadsafety == 1
        assert zefirdb.Binary is memoryview


class TestEntryPointRegistration:
    """Test SQLAlchemy dialect entry points resolve correctly."""

    def test_zefirdb_dialect_resolves(self):
        """create_engine('sqlite+zefirdb://') resolves to ZefirDialect."""
        engine = create_engine("sqlite+zefirdb:///:memory:")
        assert isinstance(engine.dialect, ZefirDialect)


# ── Phase 2: Extended Integration Tests ──────────────────────────


class TestSQLFeatureCoverage:
    """Test SQL features work through SQLAlchemy with zefirdb dialect."""

    @pytest.fixture
    def engine(self):
        return create_engine("sqlite+zefirdb:///:memory:")

    def test_transaction_commit_rollback(self, engine):
        """Explicit commit and rollback work correctly."""
        with engine.connect() as conn:
            conn.execute(text("CREATE TABLE txn_test (id INTEGER, val TEXT)"))
            conn.commit()

            # Insert and rollback
            conn.execute(text("INSERT INTO txn_test VALUES (1, 'should_vanish')"))
            conn.rollback()

            result = conn.execute(text("SELECT COUNT(*) FROM txn_test"))
            assert result.scalar() == 0

            # Insert and commit
            conn.execute(text("INSERT INTO txn_test VALUES (2, 'should_stay')"))
            conn.commit()

            result = conn.execute(text("SELECT val FROM txn_test WHERE id = 2"))
            assert result.scalar() == "should_stay"

    def test_multiple_tables_with_join(self, engine):
        """ORM with multiple related tables and JOIN queries."""
        from sqlalchemy import ForeignKey
        from sqlalchemy.orm import relationship

        Base = declarative_base()

        class Author(Base):
            __tablename__ = "authors"
            id = Column(Integer, primary_key=True)
            name = Column(String(100))
            books = relationship("Book", back_populates="author")

        class Book(Base):
            __tablename__ = "books"
            id = Column(Integer, primary_key=True)
            title = Column(String(200))
            author_id = Column(Integer, ForeignKey("authors.id"))
            author = relationship("Author", back_populates="books")

        Base.metadata.create_all(engine)

        with Session(engine) as session:
            a = Author(name="Tolkien")
            a.books = [Book(title="The Hobbit"), Book(title="LOTR")]
            session.add(a)
            session.commit()

            result = (
                session.query(Book)
                .join(Author)
                .filter(Author.name == "Tolkien")
                .all()
            )
            assert len(result) == 2
            assert {b.title for b in result} == {"The Hobbit", "LOTR"}

    def test_batch_insert_via_orm(self, engine):
        """Adding multiple ORM objects in one session."""
        Base = declarative_base()

        class Record(Base):
            __tablename__ = "records"
            id = Column(Integer, primary_key=True)
            value = Column(Integer)

        Base.metadata.create_all(engine)

        with Session(engine) as session:
            session.add_all([Record(value=i) for i in range(100)])
            session.commit()

            count = session.query(Record).count()
            assert count == 100

    def test_null_handling(self, engine):
        """NULL values round-trip correctly."""
        with engine.connect() as conn:
            conn.execute(text("CREATE TABLE nullable (id INTEGER, val TEXT)"))
            conn.execute(text("INSERT INTO nullable VALUES (1, NULL)"))
            conn.commit()

            result = conn.execute(text("SELECT val FROM nullable WHERE id = 1"))
            assert result.scalar() is None

    def test_unicode_data(self, engine):
        """Unicode strings round-trip correctly."""
        with engine.connect() as conn:
            conn.execute(text("CREATE TABLE uni (id INTEGER, val TEXT)"))
            conn.execute(text("INSERT INTO uni VALUES (1, '日本語テスト')"))
            conn.execute(text("INSERT INTO uni VALUES (2, '🚀🎉')"))
            conn.commit()

            rows = conn.execute(text("SELECT val FROM uni ORDER BY id")).fetchall()
            assert rows[0][0] == "日本語テスト"
            assert rows[1][0] == "🚀🎉"

    def test_datetime_handling(self, engine):
        """Datetime values round-trip as strings since supports_native_datetime=False."""
        from datetime import datetime

        Base = declarative_base()

        class Event(Base):
            __tablename__ = "events"
            id = Column(Integer, primary_key=True)
            name = Column(String(100))
            ts = Column(String)  # Store as string — no native datetime

        Base.metadata.create_all(engine)

        now = datetime.now().isoformat()
        with Session(engine) as session:
            session.add(Event(name="launch", ts=now))
            session.commit()

            event = session.query(Event).first()
            assert event.ts == now

    def test_sql_syntax_error(self, engine):
        """SQL errors propagate correctly through SQLAlchemy."""
        from sqlalchemy.exc import DatabaseError as SADatabaseError

        with engine.connect() as conn:
            with pytest.raises(SADatabaseError):
                conn.execute(text("SELEKT * FORM nonexistent"))

    def test_integrity_error_propagation(self, engine):
        """Unique constraint violations raise IntegrityError."""
        from sqlalchemy.exc import IntegrityError as SAIntegrityError

        with engine.connect() as conn:
            conn.execute(text("CREATE TABLE uniq (id INTEGER PRIMARY KEY, email TEXT UNIQUE)"))
            conn.execute(text("INSERT INTO uniq VALUES (1, 'a@b.com')"))
            conn.commit()

            with pytest.raises(SAIntegrityError):
                conn.execute(text("INSERT INTO uniq VALUES (2, 'a@b.com')"))

    def test_multiple_connections_same_engine(self, engine):
        """Engine handles multiple sequential connections."""
        with engine.connect() as conn:
            conn.execute(text("CREATE TABLE multi (id INTEGER)"))
            conn.execute(text("INSERT INTO multi VALUES (1)"))
            conn.commit()

        with engine.connect() as conn:
            result = conn.execute(text("SELECT * FROM multi"))
            assert result.fetchall() == [(1,)]

    def test_context_manager_cleanup(self, engine):
        """engine.connect() as context manager properly cleans up."""
        # Should not leak connections or raise on exit
        for _ in range(10):
            with engine.connect() as conn:
                conn.execute(text("SELECT 1"))

    def test_large_text_data(self, engine):
        """Large text values round-trip correctly."""
        with engine.connect() as conn:
            conn.execute(text("CREATE TABLE big (id INTEGER, content TEXT)"))
            large = "x" * 100_000
            conn.execute(text("INSERT INTO big VALUES (1, :content)"), {"content": large})
            conn.commit()

            result = conn.execute(text("SELECT content FROM big WHERE id = 1"))
            assert result.scalar() == large
