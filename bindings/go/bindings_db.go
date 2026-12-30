package zefirdb // import "github.com/ZefirDB/ZefirDB/go"

import (
	"errors"
	"fmt"
	"runtime"
	"unsafe"

	"github.com/ebitengine/purego"
)

// package-level errors
var (
	ErrZefirBusy         = errors.New("zefirdb: database is busy")
	ErrZefirInterrupt    = errors.New("zefirdb: interrupted")
	ErrZefirGeneric      = errors.New("zefirdb: error")
	ErrZefirMisuse       = errors.New("zefirdb: API misuse")
	ErrZefirConstraint   = errors.New("zefirdb: constraint failed")
	ErrZefirReadOnly     = errors.New("zefirdb: database is readonly")
	ErrZefirDatabaseFull = errors.New("zefirdb: database is full")
	ErrZefirNotADb       = errors.New("zefirdb: not a database")
	ErrZefirCorrupt      = errors.New("zefirdb: database is corrupt")
	ErrZefirMismatch     = errors.New("zefirdb: datatype mismatch")
)

// DefaultBusyTimeout is the default busy timeout in milliseconds (5 seconds).
// This matches common SQLite production recommendations. Set _busy_timeout=-1
// in the DSN to disable the busy handler completely.
const DefaultBusyTimeout = 5000

// define all necessary constants first
type ZefirStatusCode int32

const (
	ZEFIRDB_OK            ZefirStatusCode = 0
	ZEFIRDB_DONE          ZefirStatusCode = 1
	ZEFIRDB_ROW           ZefirStatusCode = 2
	ZEFIRDB_IO            ZefirStatusCode = 3
	ZEFIRDB_BUSY          ZefirStatusCode = 4
	ZEFIRDB_INTERRUPT     ZefirStatusCode = 5
	ZEFIRDB_ERROR         ZefirStatusCode = 127
	ZEFIRDB_MISUSE        ZefirStatusCode = 128
	ZEFIRDB_CONSTRAINT    ZefirStatusCode = 129
	ZEFIRDB_READONLY      ZefirStatusCode = 130
	ZEFIRDB_DATABASE_FULL ZefirStatusCode = 131
	ZEFIRDB_NOTADB        ZefirStatusCode = 132
	ZEFIRDB_CORRUPT       ZefirStatusCode = 133
	ZEFIRDB_MISMATCH      ZefirStatusCode = 135
)

type ZefirType int32

const (
	ZEFIRDB_TYPE_UNKNOWN ZefirType = 0
	ZEFIRDB_TYPE_INTEGER ZefirType = 1
	ZEFIRDB_TYPE_REAL    ZefirType = 2
	ZEFIRDB_TYPE_TEXT    ZefirType = 3
	ZEFIRDB_TYPE_BLOB    ZefirType = 4
	ZEFIRDB_TYPE_NULL    ZefirType = 5
)

type ZefirTracingLevel int32

const (
	ZEFIRDB_TRACING_LEVEL_ERROR ZefirTracingLevel = 1
	ZEFIRDB_TRACING_LEVEL_WARN  ZefirTracingLevel = 2
	ZEFIRDB_TRACING_LEVEL_INFO  ZefirTracingLevel = 3
	ZEFIRDB_TRACING_LEVEL_DEBUG ZefirTracingLevel = 4
	ZEFIRDB_TRACING_LEVEL_TRACE ZefirTracingLevel = 5
)

// define opaque pointers as-is and accept them as exact arguments
type zefirdb_database_t struct{}
type zefirdb_connection_t struct{}
type zefirdb_statement_t struct{}

type ZefirDatabase *zefirdb_database_t
type ZefirConnection *zefirdb_connection_t
type ZefirStatement *zefirdb_statement_t

// define all public binding types
type ZefirLog struct {
	Message   string
	Target    string
	File      string
	Timestamp uint64
	Line      uint
	Level     ZefirTracingLevel
}

type ZefirConfig struct {
	// Logger is an optional callback invoked by the library.
	Logger   func(log ZefirLog)
	LogLevel string // zero-terminated C string expected by C; wrapper converts
}

type ZefirDatabaseEncryptionOpts struct {
	Cipher string
	Hexkey string
}

type ZefirDatabaseConfig struct {
	// Path to the database file or ":memory:"
	Path string
	// Optional comma separated list of experimental features to enable
	ExperimentalFeatures string
	// Parameter which defines who drives the IO - callee or the caller
	AsyncIO bool
	// optional VFS parameter explicitly specifying FS backend for the database.
	// Available options are:
	// - "memory": in-memory backend
	// - "syscall": generic syscall backend
	// - "io_uring": IO uring (supported only on Linux)
	// - "experimental_win_iocp": Windows IOCP [experimental](supported only on Windows)
	Vfs string
	// optional encryption parameters
	// as encryption is experimental - ExperimentalFeatures must have "encryption" in the list
	Encryption ZefirDatabaseEncryptionOpts
	// BusyTimeout in milliseconds (0 = no timeout, immediate SQLITE_BUSY)
	BusyTimeout int
}

// define all necessary private C structs
type zefirdb_slice_ref_t struct {
	ptr uintptr
	len uintptr
}

type zefirdb_log_t struct {
	message   uintptr // const char*
	target    uintptr // const char*
	file      uintptr // const char*
	timestamp uint64
	line      uint  // size_t
	level     int32 // zefirdb_tracing_level_t
}

type zefirdb_config_t struct {
	logger    uintptr // void (*logger)(const zefirdb_log_t *log)
	log_level uintptr
}

type zefirdb_database_config_t struct {
	async_io              uint64  // non-zero value interpreted as async IO
	path                  uintptr // const char*
	experimental_features uintptr // const char* or null
	vfs                   uintptr // const char* or null
	encryption_cipher     uintptr // const char* or null
	encryption_hexkey     uintptr // const char* or null
	page_codec            uintptr // const zefirdb_page_codec_v1_t* or null
	open_flags            uint32
}

// C extern method types
type zefirdb_status_code_t = int32

// then, define C extern methods
var (
	c_zefirdb_setup                            func(config *zefirdb_config_t, error_opt_out **byte) zefirdb_status_code_t
	c_zefirdb_database_new                     func(config *zefirdb_database_config_t, database **zefirdb_database_t, error_opt_out **byte) zefirdb_status_code_t
	c_zefirdb_database_open                    func(database ZefirDatabase, error_opt_out **byte) zefirdb_status_code_t
	c_zefirdb_database_connect                 func(self ZefirDatabase, connection **zefirdb_connection_t, error_opt_out **byte) zefirdb_status_code_t
	c_zefirdb_connection_get_autocommit        func(self ZefirConnection) bool
	c_zefirdb_connection_set_busy_timeout_ms   func(self ZefirConnection, timeout_ms int64)
	c_zefirdb_connection_last_insert_rowid     func(self ZefirConnection) int64
	c_zefirdb_connection_prepare_single        func(self ZefirConnection, sql string, statement **zefirdb_statement_t, error_opt_out **byte) zefirdb_status_code_t
	c_zefirdb_connection_prepare_first         func(self ZefirConnection, sql string, statement **zefirdb_statement_t, tail_idx *uintptr, error_opt_out **byte) zefirdb_status_code_t
	c_zefirdb_connection_close                 func(self ZefirConnection, error_opt_out **byte) zefirdb_status_code_t
	c_zefirdb_statement_execute                func(self ZefirStatement, rows_changes *uint64, error_opt_out **byte) zefirdb_status_code_t
	c_zefirdb_statement_step                   func(self ZefirStatement, error_opt_out **byte) zefirdb_status_code_t
	c_zefirdb_statement_run_io                 func(self ZefirStatement, error_opt_out **byte) zefirdb_status_code_t
	c_zefirdb_statement_reset                  func(self ZefirStatement, error_opt_out **byte) zefirdb_status_code_t
	c_zefirdb_statement_finalize               func(self ZefirStatement, error_opt_out **byte) zefirdb_status_code_t
	c_zefirdb_statement_n_change               func(self ZefirStatement) int64
	c_zefirdb_statement_column_count           func(self ZefirStatement) int64
	c_zefirdb_statement_column_name            func(self ZefirStatement, index uintptr) uintptr
	c_zefirdb_statement_column_decltype        func(self ZefirStatement, index uintptr) uintptr
	c_zefirdb_statement_row_value_kind         func(self ZefirStatement, index uintptr) int32
	c_zefirdb_statement_row_value_bytes_count  func(self ZefirStatement, index uintptr) int64
	c_zefirdb_statement_row_value_bytes_ptr    func(self ZefirStatement, index uintptr) uintptr
	c_zefirdb_statement_row_value_int          func(self ZefirStatement, index uintptr) int64
	c_zefirdb_statement_row_value_double       func(self ZefirStatement, index uintptr) float64
	c_zefirdb_statement_named_position         func(self ZefirStatement, name string) int64
	c_zefirdb_statement_parameters_count       func(self ZefirStatement) int64
	c_zefirdb_statement_parameter_name         func(self ZefirStatement, index int64) uintptr
	c_zefirdb_statement_bind_positional_null   func(self ZefirStatement, position uintptr) zefirdb_status_code_t
	c_zefirdb_statement_bind_positional_int    func(self ZefirStatement, position uintptr, value int64) zefirdb_status_code_t
	c_zefirdb_statement_bind_positional_double func(self ZefirStatement, position uintptr, value float64) zefirdb_status_code_t
	c_zefirdb_statement_bind_positional_blob   func(self ZefirStatement, position uintptr, ptr *byte, len uintptr) zefirdb_status_code_t
	c_zefirdb_statement_bind_positional_text   func(self ZefirStatement, position uintptr, ptr *byte, len uintptr) zefirdb_status_code_t
	c_zefirdb_str_deinit                       func(self uintptr)
	c_zefirdb_database_deinit                  func(self ZefirDatabase)
	c_zefirdb_connection_deinit                func(self ZefirConnection)
	c_zefirdb_statement_deinit                 func(self ZefirStatement)
)

// implement a function to register extern methods from loaded lib
// DO NOT load lib - as it will be done externally
func registerZefirDb(handle uintptr) error {
	purego.RegisterLibFunc(&c_zefirdb_setup, handle, "zefirdb_setup")
	purego.RegisterLibFunc(&c_zefirdb_database_new, handle, "zefirdb_database_new")
	purego.RegisterLibFunc(&c_zefirdb_database_open, handle, "zefirdb_database_open")
	purego.RegisterLibFunc(&c_zefirdb_database_connect, handle, "zefirdb_database_connect")
	purego.RegisterLibFunc(&c_zefirdb_connection_get_autocommit, handle, "zefirdb_connection_get_autocommit")
	purego.RegisterLibFunc(&c_zefirdb_connection_set_busy_timeout_ms, handle, "zefirdb_connection_set_busy_timeout_ms")
	purego.RegisterLibFunc(&c_zefirdb_connection_last_insert_rowid, handle, "zefirdb_connection_last_insert_rowid")
	purego.RegisterLibFunc(&c_zefirdb_connection_prepare_single, handle, "zefirdb_connection_prepare_single")
	purego.RegisterLibFunc(&c_zefirdb_connection_prepare_first, handle, "zefirdb_connection_prepare_first")
	purego.RegisterLibFunc(&c_zefirdb_connection_close, handle, "zefirdb_connection_close")
	purego.RegisterLibFunc(&c_zefirdb_statement_execute, handle, "zefirdb_statement_execute")
	purego.RegisterLibFunc(&c_zefirdb_statement_step, handle, "zefirdb_statement_step")
	purego.RegisterLibFunc(&c_zefirdb_statement_run_io, handle, "zefirdb_statement_run_io")
	purego.RegisterLibFunc(&c_zefirdb_statement_reset, handle, "zefirdb_statement_reset")
	purego.RegisterLibFunc(&c_zefirdb_statement_finalize, handle, "zefirdb_statement_finalize")
	purego.RegisterLibFunc(&c_zefirdb_statement_n_change, handle, "zefirdb_statement_n_change")
	purego.RegisterLibFunc(&c_zefirdb_statement_column_count, handle, "zefirdb_statement_column_count")
	purego.RegisterLibFunc(&c_zefirdb_statement_column_name, handle, "zefirdb_statement_column_name")
	purego.RegisterLibFunc(&c_zefirdb_statement_column_decltype, handle, "zefirdb_statement_column_decltype")
	purego.RegisterLibFunc(&c_zefirdb_statement_row_value_kind, handle, "zefirdb_statement_row_value_kind")
	purego.RegisterLibFunc(&c_zefirdb_statement_row_value_bytes_count, handle, "zefirdb_statement_row_value_bytes_count")
	purego.RegisterLibFunc(&c_zefirdb_statement_row_value_bytes_ptr, handle, "zefirdb_statement_row_value_bytes_ptr")
	purego.RegisterLibFunc(&c_zefirdb_statement_row_value_int, handle, "zefirdb_statement_row_value_int")
	purego.RegisterLibFunc(&c_zefirdb_statement_row_value_double, handle, "zefirdb_statement_row_value_double")
	purego.RegisterLibFunc(&c_zefirdb_statement_named_position, handle, "zefirdb_statement_named_position")
	purego.RegisterLibFunc(&c_zefirdb_statement_parameters_count, handle, "zefirdb_statement_parameters_count")
	purego.RegisterLibFunc(&c_zefirdb_statement_parameter_name, handle, "zefirdb_statement_parameter_name")
	purego.RegisterLibFunc(&c_zefirdb_statement_bind_positional_null, handle, "zefirdb_statement_bind_positional_null")
	purego.RegisterLibFunc(&c_zefirdb_statement_bind_positional_int, handle, "zefirdb_statement_bind_positional_int")
	purego.RegisterLibFunc(&c_zefirdb_statement_bind_positional_double, handle, "zefirdb_statement_bind_positional_double")
	purego.RegisterLibFunc(&c_zefirdb_statement_bind_positional_blob, handle, "zefirdb_statement_bind_positional_blob")
	purego.RegisterLibFunc(&c_zefirdb_statement_bind_positional_text, handle, "zefirdb_statement_bind_positional_text")
	purego.RegisterLibFunc(&c_zefirdb_str_deinit, handle, "zefirdb_str_deinit")
	purego.RegisterLibFunc(&c_zefirdb_database_deinit, handle, "zefirdb_database_deinit")
	purego.RegisterLibFunc(&c_zefirdb_connection_deinit, handle, "zefirdb_connection_deinit")
	purego.RegisterLibFunc(&c_zefirdb_statement_deinit, handle, "zefirdb_statement_deinit")
	return nil
}

// Helper: map status code to default error kind
func statusToError(status ZefirStatusCode, msg string) error {
	var base error
	switch status {
	case ZEFIRDB_BUSY:
		base = ErrZefirBusy
	case ZEFIRDB_INTERRUPT:
		base = ErrZefirInterrupt
	case ZEFIRDB_ERROR:
		base = ErrZefirGeneric
	case ZEFIRDB_MISUSE:
		base = ErrZefirMisuse
	case ZEFIRDB_CONSTRAINT:
		base = ErrZefirConstraint
	case ZEFIRDB_READONLY:
		base = ErrZefirReadOnly
	case ZEFIRDB_DATABASE_FULL:
		base = ErrZefirDatabaseFull
	case ZEFIRDB_NOTADB:
		base = ErrZefirNotADb
	case ZEFIRDB_CORRUPT:
		base = ErrZefirCorrupt
	case ZEFIRDB_MISMATCH:
		base = ErrZefirMismatch
	default:
		// for unknown error codes, fallback to generic
		base = ErrZefirGeneric
	}
	if msg != "" {
		return fmt.Errorf("%w: %s", base, msg)
	}
	return base
}

func decodeAndFreeCString(p *byte) string {
	return decodeAndFreeCStringRaw(uintptr(unsafe.Pointer(p)))
}

func decodeAndFreeCStringRaw(p uintptr) string {
	if p == 0 {
		return ""
	}
	// determine length
	var n uintptr
	for {
		b := *(*byte)(unsafe.Pointer(p + n))
		if b == 0 {
			break
		}
		n++
	}
	s := string(unsafe.Slice((*byte)(unsafe.Pointer(p)), n))
	// free C-allocated string
	c_zefirdb_str_deinit(p)
	return s
}

func decodeCStringNoFree(p uintptr) string {
	if p == 0 {
		return ""
	}
	cur := (*byte)(unsafe.Pointer(p))
	// determine length
	var n uintptr
	for {
		b := *(*byte)(unsafe.Pointer(uintptr(unsafe.Pointer(cur)) + n))
		if b == 0 {
			break
		}
		n++
	}
	return string(unsafe.Slice(cur, n))
}

func makeCStringBytes(s string) ([]byte, uintptr) {
	if s == "" {
		return nil, 0
	}
	b := make([]byte, 0, len(s)+1)
	b = append(b, s...)
	b = append(b, 0)
	return b, uintptr(unsafe.Pointer(&b[0]))
}

// ------- Logger callback plumbing --------
var (
	loggerCallback uintptr
	loggerHandler  func(ZefirLog)
)

func init() {
	loggerCallback = purego.NewCallback(func(p uintptr) uintptr {
		if p == 0 || loggerHandler == nil {
			return 0
		}
		cl := (*zefirdb_log_t)(unsafe.Pointer(p))
		log := ZefirLog{
			Message:   decodeCStringNoFree(cl.message),
			Target:    decodeCStringNoFree(cl.target),
			File:      decodeCStringNoFree(cl.file),
			Timestamp: cl.timestamp,
			Line:      uint(cl.line),
			Level:     ZefirTracingLevel(cl.level),
		}
		// SAFETY: strings are copied above; no freeing needed.
		loggerHandler(log)
		return 0
	})
}

// Go wrappers over imported C bindings

// zefirdb_setup sets up global database info.
func zefirdb_setup(config ZefirConfig) error {
	var cconf zefirdb_config_t
	// Set logger callback
	if config.Logger != nil {
		loggerHandler = config.Logger
		cconf.logger = loggerCallback
	}
	// Log level C-string pointer
	var levelBytes []byte
	levelBytes, cconf.log_level = makeCStringBytes(config.LogLevel)
	var errPtr *byte
	status := c_zefirdb_setup(&cconf, &errPtr)
	// Keep Go memory alive during C call
	runtime.KeepAlive(levelBytes)
	if status == int32(ZEFIRDB_OK) {
		return nil
	}
	msg := decodeAndFreeCString(errPtr)
	return statusToError(ZefirStatusCode(status), msg)
}

// zefirdb_database_new creates database holder but do not open it.
func zefirdb_database_new(config ZefirDatabaseConfig) (ZefirDatabase, error) {
	var cconf zefirdb_database_config_t
	var pathBytes []byte
	var expBytes []byte
	var vfsBytes []byte
	var encryptionCipherBytes []byte
	var encryptionHexkeyBytes []byte
	pathBytes, cconf.path = makeCStringBytes(config.Path)
	if config.ExperimentalFeatures != "" {
		expBytes, cconf.experimental_features = makeCStringBytes(config.ExperimentalFeatures)
	}
	if config.Vfs != "" {
		vfsBytes, cconf.vfs = makeCStringBytes(config.Vfs)
	}
	if config.Encryption.Cipher != "" {
		encryptionCipherBytes, cconf.encryption_cipher = makeCStringBytes(config.Encryption.Cipher)
	}
	if config.Encryption.Hexkey != "" {
		encryptionHexkeyBytes, cconf.encryption_hexkey = makeCStringBytes(config.Encryption.Hexkey)
	}
	cconf.async_io = 0
	if config.AsyncIO {
		cconf.async_io = 1
	}

	var db *zefirdb_database_t
	var errPtr *byte
	status := c_zefirdb_database_new(&cconf, &db, &errPtr)
	runtime.KeepAlive(pathBytes)
	runtime.KeepAlive(expBytes)
	runtime.KeepAlive(vfsBytes)
	runtime.KeepAlive(encryptionCipherBytes)
	runtime.KeepAlive(encryptionHexkeyBytes)
	if status == int32(ZEFIRDB_OK) {
		return ZefirDatabase(db), nil
	}
	msg := decodeAndFreeCString(errPtr)
	return nil, statusToError(ZefirStatusCode(status), msg)
}

// zefirdb_database_open opens the database.
func zefirdb_database_open(database ZefirDatabase) error {
	var errPtr *byte
	status := c_zefirdb_database_open(database, &errPtr)
	if status == int32(ZEFIRDB_OK) {
		return nil
	}
	msg := decodeAndFreeCString(errPtr)
	return statusToError(ZefirStatusCode(status), msg)
}

// zefirdb_database_connect connects to the database and returns a connection.
func zefirdb_database_connect(self ZefirDatabase) (ZefirConnection, error) {
	var conn *zefirdb_connection_t
	var errPtr *byte
	status := c_zefirdb_database_connect(self, &conn, &errPtr)
	if status == int32(ZEFIRDB_OK) {
		return ZefirConnection(conn), nil
	}
	msg := decodeAndFreeCString(errPtr)
	return nil, statusToError(ZefirStatusCode(status), msg)
}

// zefirdb_connection_get_autocommit returns the autocommit state of the connection.
func zefirdb_connection_get_autocommit(self ZefirConnection) bool {
	return c_zefirdb_connection_get_autocommit(self)
}

// zefirdb_connection_set_busy_timeout_ms sets busy timeout for the connection
func zefirdb_connection_set_busy_timeout_ms(self ZefirConnection, timeoutMs int64) {
	c_zefirdb_connection_set_busy_timeout_ms(self, timeoutMs)
}

// zefirdb_connection_last_insert_rowid returns last insert rowid.
func zefirdb_connection_last_insert_rowid(self ZefirConnection) int64 {
	return c_zefirdb_connection_last_insert_rowid(self)
}

// zefirdb_connection_prepare_single prepares a single statement in a connection.
func zefirdb_connection_prepare_single(self ZefirConnection, sql string) (ZefirStatement, error) {
	var stmt *zefirdb_statement_t
	var errPtr *byte
	status := c_zefirdb_connection_prepare_single(self, sql, &stmt, &errPtr)
	if status == int32(ZEFIRDB_OK) {
		return ZefirStatement(stmt), nil
	}
	msg := decodeAndFreeCString(errPtr)
	return nil, statusToError(ZefirStatusCode(status), msg)
}

// zefirdb_connection_prepare_first prepares the first statement from a string containing multiple statements.
func zefirdb_connection_prepare_first(self ZefirConnection, sql string) (ZefirStatement, int, error) {
	var stmt *zefirdb_statement_t
	var tail uintptr
	var errPtr *byte
	status := c_zefirdb_connection_prepare_first(self, sql, &stmt, &tail, &errPtr)
	if status == int32(ZEFIRDB_OK) {
		return ZefirStatement(stmt), int(tail), nil
	}
	msg := decodeAndFreeCString(errPtr)
	return nil, 0, statusToError(ZefirStatusCode(status), msg)
}

// zefirdb_connection_close closes the connection preventing any further operations.
func zefirdb_connection_close(self ZefirConnection) error {
	var errPtr *byte
	status := c_zefirdb_connection_close(self, &errPtr)
	if status == int32(ZEFIRDB_OK) {
		return nil
	}
	msg := decodeAndFreeCString(errPtr)
	return statusToError(ZefirStatusCode(status), msg)
}

// zefirdb_statement_execute executes a single statement
// * execute returns ZEFIRDB_DONE if execution completed
// * execute returns ZEFIRDB_IO if async_io was set and execution needs IO in order to make progress
func zefirdb_statement_execute(self ZefirStatement) (ZefirStatusCode, uint64, error) {
	var changes uint64
	var errPtr *byte
	status := c_zefirdb_statement_execute(self, &changes, &errPtr)
	switch ZefirStatusCode(status) {
	case ZEFIRDB_OK, ZEFIRDB_DONE, ZEFIRDB_ROW, ZEFIRDB_IO:
		return ZefirStatusCode(status), changes, nil
	default:
		msg := decodeAndFreeCString(errPtr)
		return ZefirStatusCode(status), 0, statusToError(ZefirStatusCode(status), msg)
	}
}

// zefirdb_statement_step steps statement execution once. Returns DONE, ROW, IO, or error.
func zefirdb_statement_step(self ZefirStatement) (ZefirStatusCode, error) {
	var errPtr *byte
	status := c_zefirdb_statement_step(self, &errPtr)
	switch ZefirStatusCode(status) {
	case ZEFIRDB_OK, ZEFIRDB_DONE, ZEFIRDB_ROW, ZEFIRDB_IO:
		return ZefirStatusCode(status), nil
	default:
		msg := decodeAndFreeCString(errPtr)
		return ZefirStatusCode(status), statusToError(ZefirStatusCode(status), msg)
	}
}

// zefirdb_statement_run_io executes one iteration of underlying IO backend after ZEFIRDB_IO.
func zefirdb_statement_run_io(self ZefirStatement) error {
	var errPtr *byte
	status := c_zefirdb_statement_run_io(self, &errPtr)
	if status == int32(ZEFIRDB_OK) {
		return nil
	}
	msg := decodeAndFreeCString(errPtr)
	return statusToError(ZefirStatusCode(status), msg)
}

// zefirdb_statement_reset resets a statement.
// this method must be called in order to cleanup statement resources and prepare it for re-execution
// any pending execution will be aborted - be careful and in certain cases ensure that zefirdb_statement_finalize called before zefirdb_statement_reset
func zefirdb_statement_reset(self ZefirStatement) error {
	var errPtr *byte
	status := c_zefirdb_statement_reset(self, &errPtr)
	if status == int32(ZEFIRDB_OK) {
		return nil
	}
	msg := decodeAndFreeCString(errPtr)
	return statusToError(ZefirStatusCode(status), msg)
}

// zefirdb_statement_finalize finalizes a statement.
func zefirdb_statement_finalize(self ZefirStatement) error {
	var errPtr *byte
	status := c_zefirdb_statement_finalize(self, &errPtr)
	if status == int32(ZEFIRDB_OK) {
		return nil
	}
	msg := decodeAndFreeCString(errPtr)
	return statusToError(ZefirStatusCode(status), msg)
}

// zefirdb_statement_n_change returns amount of row modifications (insert/delete operations) made by the most recent executed statement.
func zefirdb_statement_n_change(self ZefirStatement) int64 {
	return c_zefirdb_statement_n_change(self)
}

// zefirdb_statement_column_count returns the number of columns.
func zefirdb_statement_column_count(self ZefirStatement) int64 {
	return c_zefirdb_statement_column_count(self)
}

// zefirdb_statement_column_name returns the column name at the index.
// The underlying C string is freed automatically.
func zefirdb_statement_column_name(self ZefirStatement, index int) string {
	ptr := c_zefirdb_statement_column_name(self, uintptr(index))
	return decodeAndFreeCStringRaw(ptr)
}

// zefirdb_statement_column_decltype returns the column declared type at the index
// (e.g. "INTEGER", "TEXT", "DATETIME", etc.). Returns empty string if not available.
// The underlying C string is freed automatically.
func zefirdb_statement_column_decltype(self ZefirStatement, index int) string {
	ptr := c_zefirdb_statement_column_decltype(self, uintptr(index))
	if ptr == 0 {
		return ""
	}
	return decodeAndFreeCStringRaw(ptr)
}

// zefirdb_statement_row_value_kind returns the row value kind at index.
func zefirdb_statement_row_value_kind(self ZefirStatement, index int) ZefirType {
	return ZefirType(c_zefirdb_statement_row_value_kind(self, uintptr(index)))
}

// zefirdb_statement_row_value_bytes_count returns number of bytes for BLOB or TEXT, -1 otherwise.
func zefirdb_statement_row_value_bytes_count(self ZefirStatement, index int) int64 {
	return c_zefirdb_statement_row_value_bytes_count(self, uintptr(index))
}

// zefirdb_statement_row_value_bytes_ptr returns pointer to start of BLOB/TEXT slice, or nil otherwise.
func zefirdb_statement_row_value_bytes_ptr(self ZefirStatement, index int) uintptr {
	return c_zefirdb_statement_row_value_bytes_ptr(self, uintptr(index))
}

// zefirdb_statement_row_value_int returns INTEGER value at index, or 0 otherwise.
func zefirdb_statement_row_value_int(self ZefirStatement, index int) int64 {
	return c_zefirdb_statement_row_value_int(self, uintptr(index))
}

// zefirdb_statement_row_value_double returns REAL value at index, or 0 otherwise.
func zefirdb_statement_row_value_double(self ZefirStatement, index int) float64 {
	return c_zefirdb_statement_row_value_double(self, uintptr(index))
}

// zefirdb_statement_named_position returns named argument position in a statement.
func zefirdb_statement_named_position(self ZefirStatement, name string) int64 {
	return c_zefirdb_statement_named_position(self, name)
}

// zefirdb_statement_parameters_count returns parameters count for the statement.
func zefirdb_statement_parameters_count(self ZefirStatement) int64 {
	return c_zefirdb_statement_parameters_count(self)
}

// zefirdb_statement_parameter_name returns the name of the parameter at 1-based
// index, including its SQL prefix (e.g. ":name", "@name", "$name").
// Returns "" for positional-only parameters or out-of-range indices.
func zefirdb_statement_parameter_name(self ZefirStatement, index int) string {
	ptr := c_zefirdb_statement_parameter_name(self, int64(index))
	if ptr == 0 {
		return ""
	}
	return decodeAndFreeCStringRaw(ptr)
}

// zefirdb_statement_bind_positional_null binds a positional argument as NULL.
func zefirdb_statement_bind_positional_null(self ZefirStatement, position int) error {
	status := c_zefirdb_statement_bind_positional_null(self, uintptr(position))
	if status == int32(ZEFIRDB_OK) {
		return nil
	}
	return statusToError(ZefirStatusCode(status), "")
}

// zefirdb_statement_bind_positional_int binds a positional argument as INTEGER.
func zefirdb_statement_bind_positional_int(self ZefirStatement, position int, value int64) error {
	status := c_zefirdb_statement_bind_positional_int(self, uintptr(position), value)
	if status == int32(ZEFIRDB_OK) {
		return nil
	}
	return statusToError(ZefirStatusCode(status), "")
}

// zefirdb_statement_bind_positional_double binds a positional argument as REAL.
func zefirdb_statement_bind_positional_double(self ZefirStatement, position int, value float64) error {
	status := c_zefirdb_statement_bind_positional_double(self, uintptr(position), value)
	if status == int32(ZEFIRDB_OK) {
		return nil
	}
	return statusToError(ZefirStatusCode(status), "")
}

// zefirdb_statement_bind_positional_blob binds a positional argument as BLOB.
func zefirdb_statement_bind_positional_blob(self ZefirStatement, position int, value []byte) error {
	var ptr *byte
	var length uintptr
	if len(value) > 0 {
		ptr = &value[0]
		length = uintptr(len(value))
	}
	status := c_zefirdb_statement_bind_positional_blob(self, uintptr(position), ptr, length)
	if status == int32(ZEFIRDB_OK) {
		return nil
	}
	return statusToError(ZefirStatusCode(status), "")
}

// zefirdb_statement_bind_positional_text binds a positional argument as TEXT.
// Note: underlying C API expects a pointer and length, not a zero-terminated string.
func zefirdb_statement_bind_positional_text(self ZefirStatement, position int, value string) error {
	var ptr *byte
	var length uintptr
	if value != "" {
		// Point directly to string data; valid for the duration of the call.
		ptr = (*byte)(unsafe.Pointer(unsafe.StringData(value)))
		length = uintptr(len(value))
	}
	status := c_zefirdb_statement_bind_positional_text(self, uintptr(position), ptr, length)
	if status == int32(ZEFIRDB_OK) {
		return nil
	}
	return statusToError(ZefirStatusCode(status), "")
}

// zefirdb_database_deinit deallocates and closes a database.
// SAFETY: caller must ensure that no other code can concurrently or later call methods over deinited database.
func zefirdb_database_deinit(self ZefirDatabase) {
	c_zefirdb_database_deinit(self)
}

// zefirdb_connection_deinit deallocates and closes a connection.
// SAFETY: caller must ensure that no other code can concurrently or later call methods over deinited connection.
func zefirdb_connection_deinit(self ZefirConnection) {
	c_zefirdb_connection_deinit(self)
}

// zefirdb_statement_deinit deallocates and closes a statement.
// SAFETY: caller must ensure that no other code can concurrently or later call methods over deinited statement.
func zefirdb_statement_deinit(self ZefirStatement) {
	c_zefirdb_statement_deinit(self)
}

// Additional ergonomic helpers (the only non-direct translations):
// zefirdb_statement_row_value_bytes returns a copy of bytes for BLOB or TEXT values, nil otherwise.
func zefirdb_statement_row_value_bytes(self ZefirStatement, index int) []byte {
	n := c_zefirdb_statement_row_value_bytes_count(self, uintptr(index))
	if n <= 0 {
		return nil
	}
	ptr := c_zefirdb_statement_row_value_bytes_ptr(self, uintptr(index))
	if ptr == 0 {
		return nil
	}
	src := unsafe.Slice((*byte)(unsafe.Pointer(ptr)), n)
	dst := make([]byte, n)
	copy(dst, src)
	return dst
}

// zefirdb_statement_row_value_text returns a copy of text for TEXT values, "" otherwise.
func zefirdb_statement_row_value_text(self ZefirStatement, index int) string {
	n := c_zefirdb_statement_row_value_bytes_count(self, uintptr(index))
	if n <= 0 {
		return ""
	}
	ptr := c_zefirdb_statement_row_value_bytes_ptr(self, uintptr(index))
	if ptr == 0 {
		return ""
	}
	bs := unsafe.Slice((*byte)(unsafe.Pointer(ptr)), n)
	// converting []byte to string copies
	return string(bs)
}
