package zefirdb

import (
	"context"
	"database/sql"
	"database/sql/driver"
	"errors"
	"fmt"
	"io"
	"math"
	"net/url"
	"strings"
	"sync"
	"time"

)

// define all package level errors here
var (
	ErrZefirStmtClosed = errors.New("zefirdb: statement closed")
	ErrZefirConnClosed = errors.New("zefirdb: connection closed")
	ErrZefirRowsClosed = errors.New("zefirdb: rows closed")
	ErrZefirTxDone     = errors.New("zefirdb: transaction done")
)

// define all package level structs here

type zefirdbDbDriver struct{}

type zefirdbDbConnection struct {
	db      ZefirDatabase
	conn    ZefirConnection
	extraIo func() error

	mu          sync.Mutex
	closed      bool
	busyTimeout int // current busy timeout in milliseconds
	// keep flags for configuration if needed
	async bool
}

type zefirdbDbStatement struct {
	conn      *zefirdbDbConnection
	sql       string
	numInputs int
	closed    bool
}

type zefirdbDbRows struct {
	conn      *zefirdbDbConnection
	stmt      ZefirStatement
	columns   []string
	decltypes []string

	closed bool
	err    error
}

type zefirdbDbResult struct {
	lastInsertId int64
	rowsAffected int64
}

type zefirdbDbTx struct {
	conn *zefirdbDbConnection
	done bool
}

// register driver
func init() {
	sql.Register("zefirdb", &zefirdbDbDriver{})
}

// Extra constructor for *zefirdbDbConnection instance which can be used to intergrate with zefirdb Db driver
// extr_io parameter is the arbitrary IO function which will be executed together with zefirdb_statement_run_io
func NewConnection(conn ZefirConnection, extraIo func() error) *zefirdbDbConnection {
	return &zefirdbDbConnection{
		conn:    conn,
		extraIo: extraIo,
	}
}

// Optional helper to run global setup (logger and log level).
func Setup(config ZefirConfig) error {
	InitLibrary(LibraryConfig{})
	return zefirdb_setup(config)
}

// Implement sql.Driver methods
func (d *zefirdbDbDriver) Open(dsn string) (driver.Conn, error) {
	InitLibrary(LibraryConfig{})
	config, err := parseDSN(dsn)
	if err != nil {
		return nil, err
	}
	db, err := zefirdb_database_new(config)
	if err != nil {
		return nil, err
	}
	if err := zefirdb_database_open(db); err != nil {
		zefirdb_database_deinit(db)
		return nil, err
	}
	c, err := zefirdb_database_connect(db)
	if err != nil {
		zefirdb_database_deinit(db)
		return nil, err
	}
	// Apply busy timeout - use default if not explicitly set
	// A value of -1 in config means explicitly disabled (no timeout)
	// A value of 0 means use the default timeout
	// A positive value is used as-is
	timeout := config.BusyTimeout
	if timeout == 0 {
		timeout = DefaultBusyTimeout // Apply sensible default
	} else if timeout < 0 {
		timeout = 0 // -1 means explicitly disable
	}
	if timeout > 0 {
		zefirdb_connection_set_busy_timeout_ms(c, int64(timeout))
	}
	return &zefirdbDbConnection{
		db:          db,
		conn:        c,
		busyTimeout: timeout,
		async:       config.AsyncIO,
	}, nil
}

// --- driver.Conn and friends ---

// Ensure zefirdbDbConnection implements required interfaces.
var (
	_ driver.Conn               = (*zefirdbDbConnection)(nil)
	_ driver.ConnPrepareContext = (*zefirdbDbConnection)(nil)
	_ driver.ExecerContext      = (*zefirdbDbConnection)(nil)
	_ driver.QueryerContext     = (*zefirdbDbConnection)(nil)
	_ driver.Pinger             = (*zefirdbDbConnection)(nil)
	_ driver.ConnBeginTx        = (*zefirdbDbConnection)(nil)
)

func (c *zefirdbDbConnection) Prepare(query string) (driver.Stmt, error) {
	return c.PrepareContext(context.Background(), query)
}

func (c *zefirdbDbConnection) PrepareContext(ctx context.Context, query string) (driver.Stmt, error) {
	if err := c.checkOpen(); err != nil {
		return nil, err
	}
	// PREPARE in Prepare - do not delay that
	c.mu.Lock()
	defer c.mu.Unlock()
	if ctx.Err() != nil {
		return nil, ctx.Err()
	}
	stmt, err := zefirdb_connection_prepare_single(c.conn, query)
	if err != nil {
		return nil, err
	}
	// determine number of inputs and then finalize immediately to avoid keeping state
	num := int(zefirdb_statement_parameters_count(stmt))
	_ = zefirdb_statement_finalize(stmt)
	zefirdb_statement_deinit(stmt)

	return &zefirdbDbStatement{
		conn:      c,
		sql:       query,
		numInputs: num,
	}, nil
}

func (c *zefirdbDbConnection) Close() error {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.closed {
		return nil
	}
	// Close connection and deinit resources
	if c.conn != nil {
		_ = zefirdb_connection_close(c.conn)
		zefirdb_connection_deinit(c.conn)
		c.conn = nil
	}
	if c.db != nil {
		zefirdb_database_deinit(c.db)
		c.db = nil
	}
	c.closed = true
	return nil
}

func (c *zefirdbDbConnection) Begin() (driver.Tx, error) {
	return c.BeginTx(context.Background(), driver.TxOptions{})
}

func (c *zefirdbDbConnection) BeginTx(ctx context.Context, _ driver.TxOptions) (driver.Tx, error) {
	if err := c.checkOpen(); err != nil {
		return nil, err
	}
	// Use BEGIN (snapshot isolation)
	_, err := c.ExecContext(ctx, "BEGIN", nil)
	if err != nil {
		return nil, err
	}
	return &zefirdbDbTx{conn: c}, nil
}

func (c *zefirdbDbConnection) Ping(ctx context.Context) error {
	if err := c.checkOpen(); err != nil {
		return err
	}
	// trivial ping: simple select constant
	_, err := c.QueryContext(ctx, "SELECT 1", nil)
	if err != nil {
		return err
	}
	return nil
}

func (c *zefirdbDbConnection) ExecContext(ctx context.Context, query string, args []driver.NamedValue) (driver.Result, error) {
	if err := c.checkOpen(); err != nil {
		return nil, err
	}
	// Multi-statement support for Exec-family
	var totalAffected int64
	c.mu.Lock()
	defer c.mu.Unlock()

	offset := 0
	first := true
	var lastInsert int64 = 0
	for {
		if ctx.Err() != nil {
			return nil, ctx.Err()
		}
		rest := query[offset:]
		if strings.TrimSpace(rest) == "" {
			break
		}
		stmt, tail, err := zefirdb_connection_prepare_first(c.conn, rest)
		if err != nil {
			return nil, err
		}
		// Calculate absolute offset advance
		offset += tail

		// Bind only for the first statement
		if first {
			if err := bindArgs(stmt, args); err != nil {
				_ = zefirdb_statement_finalize(stmt)
				zefirdb_statement_deinit(stmt)
				return nil, err
			}
		}
		// Execute statement fully
		affected, err := c.executeFully(ctx, stmt)
		// finalize and deinit regardless of status
		_ = zefirdb_statement_finalize(stmt)
		zefirdb_statement_deinit(stmt)
		if err != nil {
			return nil, err
		}
		// rows affected is capped at MaxInt64
		if affected > uint64(math.MaxInt64-totalAffected) {
			totalAffected = math.MaxInt64
		} else {
			totalAffected += int64(affected)
		}
		lastInsert = zefirdb_connection_last_insert_rowid(c.conn)
		first = false
		// continue with the rest of the query string
	}
	return &zefirdbDbResult{
		lastInsertId: lastInsert,
		rowsAffected: totalAffected,
	}, nil
}

func (c *zefirdbDbConnection) QueryContext(ctx context.Context, query string, args []driver.NamedValue) (driver.Rows, error) {
	if err := c.checkOpen(); err != nil {
		return nil, err
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if ctx.Err() != nil {
		return nil, ctx.Err()
	}
	// Only single-statement queries supported here
	stmt, err := zefirdb_connection_prepare_single(c.conn, query)
	if err != nil {
		return nil, err
	}
	if err := bindArgs(stmt, args); err != nil {
		_ = zefirdb_statement_finalize(stmt)
		zefirdb_statement_deinit(stmt)
		return nil, err
	}
	// Return rows wrapper; do not step yet, leave cursor before first row
	return &zefirdbDbRows{
		conn: c,
		stmt: stmt,
	}, nil
}

func (c *zefirdbDbConnection) checkOpen() error {
	c.mu.Lock()
	defer c.mu.Unlock()
	if c.closed || c.conn == nil {
		return ErrZefirConnClosed
	}
	return nil
}

// SetBusyTimeout sets the busy timeout for this connection in milliseconds.
// Pass 0 to disable the busy handler (immediate SQLITE_BUSY on contention).
// This method is thread-safe.
func (c *zefirdbDbConnection) SetBusyTimeout(timeoutMs int) error {
	if err := c.checkOpen(); err != nil {
		return err
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if timeoutMs < 0 {
		timeoutMs = 0
	}
	zefirdb_connection_set_busy_timeout_ms(c.conn, int64(timeoutMs))
	c.busyTimeout = timeoutMs
	return nil
}

// GetBusyTimeout returns the current busy timeout in milliseconds.
// Returns 0 if the busy handler is disabled.
func (c *zefirdbDbConnection) GetBusyTimeout() int {
	c.mu.Lock()
	defer c.mu.Unlock()
	return c.busyTimeout
}

// --- Connector Pattern ---

// ConnectorOption configures a ZefirConnector.
type ConnectorOption func(*ZefirConnector)

// WithBusyTimeout sets the busy timeout in milliseconds.
// Use 0 to disable the busy handler, -1 to use the default (5000ms).
func WithBusyTimeout(ms int) ConnectorOption {
	return func(c *ZefirConnector) {
		c.busyTimeout = ms
	}
}

// ZefirConnector implements driver.Connector for programmatic configuration.
type ZefirConnector struct {
	dsn         string
	busyTimeout int // -1 = use default, 0 = disabled, >0 = custom
}

// NewConnector creates a new ZefirConnector with the given DSN and options.
// By default, uses the DefaultBusyTimeout (5000ms).
func NewConnector(dsn string, opts ...ConnectorOption) (*ZefirConnector, error) {
	c := &ZefirConnector{
		dsn:         dsn,
		busyTimeout: -1, // -1 means use default
	}
	for _, opt := range opts {
		opt(c)
	}
	return c, nil
}

// Connect implements driver.Connector.
func (c *ZefirConnector) Connect(ctx context.Context) (driver.Conn, error) {
	InitLibrary(LibraryConfig{})
	config, err := parseDSN(c.dsn)
	if err != nil {
		return nil, err
	}
	// Override busy timeout from connector if set
	if c.busyTimeout >= 0 {
		// If connector explicitly sets 0, that means disabled
		// We use -1 internally to signal "disabled" to Open logic
		if c.busyTimeout == 0 {
			config.BusyTimeout = -1 // Will be converted to 0 in Open
		} else {
			config.BusyTimeout = c.busyTimeout
		}
	}
	// If busyTimeout is -1 (use default) and DSN didn't set one, leave it as 0
	// which will trigger the default in Open()

	db, err := zefirdb_database_new(config)
	if err != nil {
		return nil, err
	}
	if err := zefirdb_database_open(db); err != nil {
		zefirdb_database_deinit(db)
		return nil, err
	}
	conn, err := zefirdb_database_connect(db)
	if err != nil {
		zefirdb_database_deinit(db)
		return nil, err
	}

	// Apply busy timeout - same logic as Open()
	timeout := config.BusyTimeout
	if timeout == 0 {
		timeout = DefaultBusyTimeout
	} else if timeout < 0 {
		timeout = 0
	}
	if timeout > 0 {
		zefirdb_connection_set_busy_timeout_ms(conn, int64(timeout))
	}

	return &zefirdbDbConnection{
		db:          db,
		conn:        conn,
		busyTimeout: timeout,
		async:       config.AsyncIO,
	}, nil
}

// Driver implements driver.Connector.
func (c *ZefirConnector) Driver() driver.Driver {
	return &zefirdbDbDriver{}
}

// Ensure ZefirConnector implements driver.Connector
var _ driver.Connector = (*ZefirConnector)(nil)

// --- driver.Stmt and friends ---

// Ensure zefirdbDbStatement implements required interfaces.
var (
	_ driver.Stmt             = (*zefirdbDbStatement)(nil)
	_ driver.StmtExecContext  = (*zefirdbDbStatement)(nil)
	_ driver.StmtQueryContext = (*zefirdbDbStatement)(nil)
)

func (s *zefirdbDbStatement) Close() error {
	s.closed = true
	return nil
}

func (s *zefirdbDbStatement) NumInput() int {
	return s.numInputs
}

func (s *zefirdbDbStatement) Exec(args []driver.Value) (driver.Result, error) {
	named := make([]driver.NamedValue, len(args))
	for i, v := range args {
		named[i] = driver.NamedValue{Ordinal: i + 1, Value: v}
	}
	return s.ExecContext(context.Background(), named)
}

func (s *zefirdbDbStatement) ExecContext(ctx context.Context, args []driver.NamedValue) (driver.Result, error) {
	if s.closed {
		return nil, ErrZefirStmtClosed
	}
	return s.conn.ExecContext(ctx, s.sql, args)
}

func (s *zefirdbDbStatement) Query(args []driver.Value) (driver.Rows, error) {
	named := make([]driver.NamedValue, len(args))
	for i, v := range args {
		named[i] = driver.NamedValue{Ordinal: i + 1, Value: v}
	}
	return s.QueryContext(context.Background(), named)
}

func (s *zefirdbDbStatement) QueryContext(ctx context.Context, args []driver.NamedValue) (driver.Rows, error) {
	if s.closed {
		return nil, ErrZefirStmtClosed
	}
	return s.conn.QueryContext(ctx, s.sql, args)
}

// --- driver.Rows ---

// Ensure zefirdbDbRows implements the required interface.
var _ driver.Rows = (*zefirdbDbRows)(nil)

func (r *zefirdbDbRows) Columns() []string {
	if r.columns != nil {
		return r.columns
	}
	n := int(zefirdb_statement_column_count(r.stmt))
	names := make([]string, n)
	decltypes := make([]string, n)
	for i := 0; i < n; i++ {
		names[i] = zefirdb_statement_column_name(r.stmt, i)
		decltypes[i] = zefirdb_statement_column_decltype(r.stmt, i)
	}
	r.columns = names
	r.decltypes = decltypes
	return r.columns
}

func (r *zefirdbDbRows) Close() error {
	if r.closed {
		return nil
	}
	r.closed = true
	_ = zefirdb_statement_finalize(r.stmt)
	zefirdb_statement_deinit(r.stmt)
	return nil
}

func (r *zefirdbDbRows) Next(dest []driver.Value) error {
	if r.closed {
		return io.EOF
	}
	// Ensure decltypes are populated
	_ = r.Columns()
	for {
		status, err := zefirdb_statement_step(r.stmt)
		if err != nil {
			r.err = err
			return err
		}
		switch status {
		case ZEFIRDB_ROW:
			// Fill destination
			n := int(zefirdb_statement_column_count(r.stmt))
			if len(dest) != n {
				return fmt.Errorf("zefirdb: expected %d dests, got %d", n, len(dest))
			}
			for i := 0; i < n; i++ {
				kind := zefirdb_statement_row_value_kind(r.stmt, i)
				switch kind {
				case ZEFIRDB_TYPE_NULL:
					dest[i] = nil
				case ZEFIRDB_TYPE_INTEGER:
					dest[i] = zefirdb_statement_row_value_int(r.stmt, i)
				case ZEFIRDB_TYPE_REAL:
					dest[i] = zefirdb_statement_row_value_double(r.stmt, i)
				case ZEFIRDB_TYPE_TEXT:
					text := zefirdb_statement_row_value_text(r.stmt, i)
					// Check if column type indicates a time value
					if i < len(r.decltypes) && isTimeColumn(r.decltypes[i]) {
						if t, err := parseTimeString(text); err == nil {
							dest[i] = t
						} else {
							dest[i] = text
						}
					} else {
						dest[i] = text
					}
				case ZEFIRDB_TYPE_BLOB:
					dest[i] = zefirdb_statement_row_value_bytes(r.stmt, i)
				default:
					dest[i] = nil
				}
			}
			return nil
		case ZEFIRDB_DONE:
			return io.EOF
		case ZEFIRDB_IO:
			// Run IO iteration
			if r.conn.extraIo != nil {
				if err := r.conn.extraIo(); err != nil {
					r.err = err
					return err
				}
			}
			if err := zefirdb_statement_run_io(r.stmt); err != nil {
				r.err = err
				return err
			}
			continue
		case ZEFIRDB_OK:
			// Continue stepping
			continue
		default:
			return ErrZefirGeneric
		}
	}
}

// --- driver.Result ---

var _ driver.Result = (*zefirdbDbResult)(nil)

func (r *zefirdbDbResult) LastInsertId() (int64, error) {
	return r.lastInsertId, nil
}

func (r *zefirdbDbResult) RowsAffected() (int64, error) {
	return r.rowsAffected, nil
}

// --- driver.Tx ---

var _ driver.Tx = (*zefirdbDbTx)(nil)

func (tx *zefirdbDbTx) Commit() error {
	if tx.done {
		return ErrZefirTxDone
	}
	_, err := tx.conn.ExecContext(context.Background(), "COMMIT", nil)
	tx.done = true
	return err
}

func (tx *zefirdbDbTx) Rollback() error {
	if tx.done {
		return ErrZefirTxDone
	}
	_, err := tx.conn.ExecContext(context.Background(), "ROLLBACK", nil)
	tx.done = true
	return err
}

// Helpers

// parseDSN supports format: <path>[?experimental=<string>&async=0|1&vfs=<string>&encryption_cipher=<string>&encryption_hexkey=<string>&_busy_timeout=<int>]
func parseDSN(dsn string) (ZefirDatabaseConfig, error) {
	config := ZefirDatabaseConfig{Path: dsn}
	qMark := strings.IndexByte(dsn, '?')
	if qMark >= 0 {
		config.Path = dsn[:qMark]
		rawQuery := dsn[qMark+1:]
		vals, err := url.ParseQuery(rawQuery)
		if err != nil {
			return ZefirDatabaseConfig{}, err
		}
		if v := vals.Get("experimental"); v != "" {
			config.ExperimentalFeatures = v
		}
		if v := vals.Get("async"); v != "" {
			config.AsyncIO = v == "1" || strings.EqualFold(v, "true") || strings.EqualFold(v, "yes")
		}
		if v := vals.Get("vfs"); v != "" {
			config.Vfs = v
		}
		if v := vals.Get("encryption_cipher"); v != "" {
			config.Encryption.Cipher = v
		}
		if v := vals.Get("encryption_hexkey"); v != "" {
			config.Encryption.Hexkey = v
		}
		if v := vals.Get("_busy_timeout"); v != "" {
			var timeout int
			if _, err := fmt.Sscanf(v, "%d", &timeout); err == nil {
				config.BusyTimeout = timeout
			}
		}
	}
	return config, nil
}

func (c *zefirdbDbConnection) executeFully(ctx context.Context, stmt ZefirStatement) (uint64, error) {
	var latest uint64
	for {
		if ctx != nil && ctx.Err() != nil {
			return 0, ctx.Err()
		}
		status, changes, err := zefirdb_statement_execute(stmt)
		if err != nil {
			return 0, err
		}
		latest = changes
		switch status {
		case ZEFIRDB_DONE:
			return latest, nil
		case ZEFIRDB_IO:
			// perform one IO iteration and retry
			if c.extraIo != nil {
				if err := c.extraIo(); err != nil {
					return 0, err
				}
			}
			if err := zefirdb_statement_run_io(stmt); err != nil {
				return 0, err
			}
			continue
		case ZEFIRDB_ROW:
			// Exhaust rows until DONE
			for {
				if ctx != nil && ctx.Err() != nil {
					return 0, ctx.Err()
				}
				st, err := zefirdb_statement_step(stmt)
				if err != nil {
					return 0, err
				}
				if st == ZEFIRDB_ROW {
					continue
				}
				if st == ZEFIRDB_DONE {
					return latest, nil
				}
				if st == ZEFIRDB_IO {
					if c.extraIo != nil {
						if err := c.extraIo(); err != nil {
							return 0, err
						}
					}
					if err := zefirdb_statement_run_io(stmt); err != nil {
						return 0, err
					}
					continue
				}
				// Continue on OK or others
			}
		case ZEFIRDB_OK:
			// keep going; step to progress
			st, err := zefirdb_statement_step(stmt)
			if err != nil {
				return 0, err
			}
			if st == ZEFIRDB_DONE {
				return latest, nil
			}
			if st == ZEFIRDB_IO {
				if c.extraIo != nil {
					if err := c.extraIo(); err != nil {
						return 0, err
					}
				}
				if err := zefirdb_statement_run_io(stmt); err != nil {
					return 0, err
				}
			}
			// and loop again
		default:
			return 0, statusToError(status, "")
		}
	}
}

// bindArgs binds ordered and named values to a statement.
// Named values are resolved via zefirdb_statement_parameter_name, otherwise ordinal positions are used (1-based).
func bindArgs(stmt ZefirStatement, args []driver.NamedValue) error {
	paramCount := int(zefirdb_statement_parameters_count(stmt))
	if paramCount >= 0 && len(args) != paramCount {
		return fmt.Errorf("zefirdb: got %d args, want %d", len(args), paramCount)
	}

	// Build bare-name → position map from statement metadata.
	// Go's database/sql strips the SQL prefix from named parameters:
	// sql.Named("a", v) arrives as Name="a", but the statement knows
	// the full name (e.g. ":a", "@a", "$a"). We strip the prefix from
	// the statement's parameter names to build the lookup table.
	var nameMap map[string]int
	if paramCount > 0 {
		nameMap = make(map[string]int, paramCount)
		for i := 1; i <= paramCount; i++ {
			pname := zefirdb_statement_parameter_name(stmt, i)
			if pname == "" {
				continue
			}
			bare := strings.TrimLeft(pname, ":@$")
			if bare != "" {
				nameMap[bare] = i
			}
		}
	}

	for idx, nv := range args {
		pos := idx + 1
		if nv.Name != "" {
			p, ok := nameMap[nv.Name]
			if !ok {
				return fmt.Errorf("zefirdb: unknown named parameter %q", nv.Name)
			}
			pos = p
		} else if nv.Ordinal > 0 {
			pos = nv.Ordinal
		}
		if err := bindOne(stmt, pos, nv.Value); err != nil {
			return err
		}
	}
	return nil
}

func bindOne(stmt ZefirStatement, position int, v any) error {
	if v == nil {
		return zefirdb_statement_bind_positional_null(stmt, position)
	}
	switch x := v.(type) {
	case int:
		return zefirdb_statement_bind_positional_int(stmt, position, int64(x))
	case int8:
		return zefirdb_statement_bind_positional_int(stmt, position, int64(x))
	case int16:
		return zefirdb_statement_bind_positional_int(stmt, position, int64(x))
	case int32:
		return zefirdb_statement_bind_positional_int(stmt, position, int64(x))
	case int64:
		return zefirdb_statement_bind_positional_int(stmt, position, x)
	case uint:
		return zefirdb_statement_bind_positional_int(stmt, position, int64(x))
	case uint8:
		return zefirdb_statement_bind_positional_int(stmt, position, int64(x))
	case uint16:
		return zefirdb_statement_bind_positional_int(stmt, position, int64(x))
	case uint32:
		return zefirdb_statement_bind_positional_int(stmt, position, int64(x))
	case uint64:
		// cap at MaxInt64 to avoid overflow
		i := int64(0)
		if x > uint64(math.MaxInt64) {
			i = math.MaxInt64
		} else {
			i = int64(x)
		}
		return zefirdb_statement_bind_positional_int(stmt, position, i)
	case float32:
		return zefirdb_statement_bind_positional_double(stmt, position, float64(x))
	case float64:
		return zefirdb_statement_bind_positional_double(stmt, position, x)
	case bool:
		if x {
			return zefirdb_statement_bind_positional_int(stmt, position, 1)
		}
		return zefirdb_statement_bind_positional_int(stmt, position, 0)
	case []byte:
		return zefirdb_statement_bind_positional_blob(stmt, position, x)
	case string:
		return zefirdb_statement_bind_positional_text(stmt, position, x)
	case time.Time:
		// encode as RFC3339Nano string
		return zefirdb_statement_bind_positional_text(stmt, position, x.Format(time.RFC3339Nano))
	default:
		// Fallback to fmt to string
		return zefirdb_statement_bind_positional_text(stmt, position, fmt.Sprint(v))
	}
}

// isTimeColumn checks if the column declared type indicates a time/date column.
// This matches the behavior of github.com/mattn/go-sqlite3.
func isTimeColumn(decltype string) bool {
	if decltype == "" {
		return false
	}
	// Case-insensitive exact match for TIMESTAMP, DATETIME, DATE
	// Matches go-sqlite3 behavior: https://github.com/mattn/go-sqlite3/blob/master/sqlite3_type.go
	upper := strings.ToUpper(decltype)
	return upper == "TIMESTAMP" || upper == "DATETIME" || upper == "DATE"
}

// SQLiteTimestampFormats are the timestamp formats supported by go-sqlite3.
// https://github.com/mattn/go-sqlite3/blob/master/sqlite3.go
var SQLiteTimestampFormats = []string{
	"2006-01-02 15:04:05.999999999-07:00",
	"2006-01-02T15:04:05.999999999-07:00",
	"2006-01-02 15:04:05.999999999",
	"2006-01-02T15:04:05.999999999",
	"2006-01-02 15:04:05",
	"2006-01-02T15:04:05",
	"2006-01-02 15:04",
	"2006-01-02T15:04",
	"2006-01-02",
}

// parseTimeString attempts to parse a string as a time.Time value.
// This matches the behavior of github.com/mattn/go-sqlite3.
func parseTimeString(s string) (time.Time, error) {
	// Strip trailing "Z" suffix before parsing (go-sqlite3 behavior)
	s = strings.TrimSuffix(s, "Z")
	for _, format := range SQLiteTimestampFormats {
		if t, err := time.ParseInLocation(format, s, time.UTC); err == nil {
			return t, nil
		}
	}
	return time.Time{}, fmt.Errorf("cannot parse %q as time", s)
}
