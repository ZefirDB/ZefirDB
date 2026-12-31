#ifndef ZEFIRDB_H
#define ZEFIRDB_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

/// SAFETY: slice with non-null ptr must points to the valid memory range [ptr..ptr + len)
/// ownership of the slice is not transferred - so its either caller owns the data or zefirdb
/// as the owner doesn't change - there is no method to free the slice reference - because:
/// 1. if zefirdb owns it - it will clean it in appropriate time
/// 2. if caller owns it - it must clean it in appropriate time with appropriate method and zefirdb doesn't know how to properly free the data
typedef struct
{
    const void *ptr;
    size_t len;
} zefirdb_slice_ref_t;

typedef enum
{
    ZEFIRDB_OK = 0,
    ZEFIRDB_DONE = 1,
    ZEFIRDB_ROW = 2,
    ZEFIRDB_IO = 3,
    ZEFIRDB_BUSY = 4,
    ZEFIRDB_INTERRUPT = 5,
    ZEFIRDB_BUSY_SNAPSHOT = 6,
    ZEFIRDB_ERROR = 127,
    ZEFIRDB_MISUSE = 128,
    ZEFIRDB_CONSTRAINT = 129,
    ZEFIRDB_READONLY = 130,
    ZEFIRDB_DATABASE_FULL = 131,
    ZEFIRDB_NOTADB = 132,
    ZEFIRDB_CORRUPT = 133,
    ZEFIRDB_IOERR = 134,
    ZEFIRDB_MISMATCH = 135,
} zefirdb_status_code_t;

// enumeration of value types supported by the database
typedef enum
{
    ZEFIRDB_TYPE_UNKNOWN = 0,
    ZEFIRDB_TYPE_INTEGER = 1,
    ZEFIRDB_TYPE_REAL = 2,
    ZEFIRDB_TYPE_TEXT = 3,
    ZEFIRDB_TYPE_BLOB = 4,
    ZEFIRDB_TYPE_NULL = 5,
} zefirdb_type_t;


typedef enum
{
    ZEFIRDB_EXTENSION_VALUE_NULL = 0,
    ZEFIRDB_EXTENSION_VALUE_INTEGER = 1,
    ZEFIRDB_EXTENSION_VALUE_FLOAT = 2,
    ZEFIRDB_EXTENSION_VALUE_TEXT = 3,
    ZEFIRDB_EXTENSION_VALUE_BLOB = 4,
    ZEFIRDB_EXTENSION_VALUE_ERROR = 5,
} zefirdb_extension_value_type_t;

typedef enum
{
    ZEFIRDB_EXTENSION_RESULT_OK = 0,
    ZEFIRDB_EXTENSION_RESULT_ERROR = 1,
    ZEFIRDB_EXTENSION_RESULT_INVALID_ARGS = 2,
    ZEFIRDB_EXTENSION_RESULT_UNKNOWN = 3,
    ZEFIRDB_EXTENSION_RESULT_OOM = 4,
    ZEFIRDB_EXTENSION_RESULT_CORRUPT = 5,
    ZEFIRDB_EXTENSION_RESULT_NOT_FOUND = 6,
    ZEFIRDB_EXTENSION_RESULT_ALREADY_EXISTS = 7,
    ZEFIRDB_EXTENSION_RESULT_PERMISSION_DENIED = 8,
    ZEFIRDB_EXTENSION_RESULT_ABORTED = 9,
    ZEFIRDB_EXTENSION_RESULT_OUT_OF_RANGE = 10,
    ZEFIRDB_EXTENSION_RESULT_UNIMPLEMENTED = 11,
    ZEFIRDB_EXTENSION_RESULT_INTERNAL = 12,
    ZEFIRDB_EXTENSION_RESULT_UNAVAILABLE = 13,
    ZEFIRDB_EXTENSION_RESULT_CUSTOM_ERROR = 14,
    ZEFIRDB_EXTENSION_RESULT_EOF = 15,
    ZEFIRDB_EXTENSION_RESULT_READ_ONLY = 16,
    ZEFIRDB_EXTENSION_RESULT_ROWID = 17,
    ZEFIRDB_EXTENSION_RESULT_ROW = 18,
    ZEFIRDB_EXTENSION_RESULT_INTERRUPT = 19,
    ZEFIRDB_EXTENSION_RESULT_BUSY = 20,
    ZEFIRDB_EXTENSION_RESULT_CONSTRAINT_VIOLATION = 21,
} zefirdb_extension_result_code_t;

typedef enum
{
    ZEFIRDB_EXTENSION_TEXT_TEXT = 0,
    ZEFIRDB_EXTENSION_TEXT_JSON = 1,
} zefirdb_extension_text_subtype_t;

typedef struct
{
    zefirdb_extension_text_subtype_t subtype;
    const uint8_t *text;
    uint32_t len;
} zefirdb_extension_text_t;

typedef struct
{
    const uint8_t *data;
    uint64_t size;
} zefirdb_extension_blob_t;

typedef struct
{
    zefirdb_extension_result_code_t code;
    zefirdb_extension_text_t *message;
} zefirdb_extension_error_t;

typedef union
{
    int64_t int_value;
    double float_value;
    const zefirdb_extension_text_t *text;
    const zefirdb_extension_blob_t *blob;
    const zefirdb_extension_error_t *error;
} zefirdb_extension_value_data_t;

typedef struct
{
    zefirdb_extension_value_type_t value_type;
    zefirdb_extension_value_data_t value;
} zefirdb_value_t;

typedef struct
{
    void *state;
} zefirdb_agg_ctx_t;

/** Frees per-registration state supplied to scalar, aggregate, or collation callbacks. */
typedef void (*zefirdb_context_destructor_t)(uintptr_t context);

/** Frees a value returned by a managed scalar or aggregate callback after ZefirDB copies it. */
typedef void (*zefirdb_value_destructor_t)(zefirdb_value_t *result);

/** Scalar callback. argv points to argc immutable zefirdb_value_t entries valid only for the call. */
typedef zefirdb_value_t (*zefirdb_scalar_function_t)(uintptr_t context, int32_t argc, const zefirdb_value_t *argv, zefirdb_context_destructor_t context_destructor, zefirdb_value_destructor_t value_destructor);

/** Aggregate initializer. Return value is passed unchanged to step/final/destructor callbacks. */
typedef zefirdb_agg_ctx_t *(*zefirdb_aggregate_init_function_t)(uintptr_t context);

/** Aggregate step callback. argv points to argc immutable zefirdb_value_t entries valid only for the call. */
typedef zefirdb_value_t (*zefirdb_aggregate_step_function_t)(uintptr_t context, zefirdb_agg_ctx_t *aggregate_context, int32_t argc, const zefirdb_value_t *argv);

/** Aggregate final callback. The aggregate_context is the value returned by the initializer. */
typedef zefirdb_value_t (*zefirdb_aggregate_final_function_t)(uintptr_t context, zefirdb_agg_ctx_t *aggregate_context);

/** Collation callback. Byte ranges are UTF-8 text valid only for the call. Return follows strcmp ordering. */
typedef int32_t (*zefirdb_collation_function_t)(uintptr_t context, const uint8_t *left_ptr, size_t left_len, const uint8_t *right_ptr, size_t right_len);

typedef enum
{
    ZEFIRDB_TRACING_LEVEL_ERROR = 1,
    ZEFIRDB_TRACING_LEVEL_WARN,
    ZEFIRDB_TRACING_LEVEL_INFO,
    ZEFIRDB_TRACING_LEVEL_DEBUG,
    ZEFIRDB_TRACING_LEVEL_TRACE,
} zefirdb_tracing_level_t;

/// opaque pointer to the ZefirDatabase instance
/// SAFETY: the database must be opened and closed only once but can be used concurrently
typedef struct zefirdb_database zefirdb_database_t;

/// opaque pointer to the ZefirConnection instance
/// SAFETY: the connection must be used exclusive and can't be accessed concurrently
typedef struct zefirdb_connection zefirdb_connection_t;

/// opaque pointer to the ZefirStatement instance
/// SAFETY: the statement must be used exclusive and can't be accessed concurrently
typedef struct zefirdb_statement zefirdb_statement_t;

// return STATIC zero-terminated C-string with zefirdb version (sem-ver string e.g. x.y.z-...)
// (this string DO NOT need to be deallocated as it static)
const char *zefirdb_version();

typedef struct
{
    /* zero-terminated C string */
    const char *message;
    /* zero-terminated C string */
    const char *target;
    /* zero-terminated C string */
    const char *file;
    uint64_t timestamp;
    size_t line;
    zefirdb_tracing_level_t level;
} zefirdb_log_t;

typedef struct
{
    /// SAFETY: zefirdb_log_t log argument fields have lifetime scoped to the logger invocation
    /// caller must ensure that data is properly copied if it wants it to have longer lifetime
    void (*logger)(const zefirdb_log_t *log);
    /* zero-terminated C string */
    const char *log_level;
} zefirdb_config_t;

typedef enum
{
    ZEFIRDB_CODEC_LOCATION_DATABASE = 0,
    ZEFIRDB_CODEC_LOCATION_WAL = 1,
} zefirdb_codec_location_t;

typedef enum
{
    ZEFIRDB_DATABASE_OPEN_DEFAULT = 0,
    ZEFIRDB_DATABASE_OPEN_READONLY = 1,
} zefirdb_database_open_flags_t;

typedef struct
{
    uint32_t page_size;
    uint8_t reserved_space;
    uint8_t is_supported;
} zefirdb_page_codec_header_info_t;

typedef int32_t (*zefirdb_page_codec_probe_header_t)(
    void *ctx,
    const uint8_t *raw_page1_prefix,
    size_t raw_len,
    zefirdb_page_codec_header_info_t *out,
    const char **error);

typedef int32_t (*zefirdb_page_codec_transform_t)(
    void *ctx,
    uint32_t page_no,
    zefirdb_codec_location_t location,
    const uint8_t *input,
    size_t input_len,
    uint8_t *output,
    size_t output_len,
    const char **error);

typedef void (*zefirdb_page_codec_destroy_t)(void *ctx);

typedef struct
{
    uint32_t abi_version;
    void *ctx;
    uint8_t reserved_space;
    /** Stable, non-secret identifier for this codec configuration. Must change whenever encoded bytes could differ. */
    uint8_t codec_id[16];
    zefirdb_page_codec_destroy_t destroy;
    zefirdb_page_codec_probe_header_t probe_header;
    zefirdb_page_codec_transform_t decode_page;
    zefirdb_page_codec_transform_t encode_page;
} zefirdb_page_codec_v1_t;

/**
 * Database description.
 */
typedef struct
{
    /** Parameter which defines who drives the IO - callee or the caller (non-zero parameter value interpreted as async IO) */
    uint64_t async_io;
    /** Path to the database file or `:memory:`
     * zero-terminated C string
     */
    const char *path;
    /** Optional comma separated list of experimental features to enable
     * zero-terminated C string or null pointer
     */
    const char *experimental_features;
    /** optional VFS parameter explicitly specifying FS backend for the database.
     * Available options are:
     * - "memory": in-memory backend
     * - "syscall": generic syscall backend
     * - "io_uring": IO uring (supported only on Linux)
	 * - "experimental_win_iocp": Windows IOCP [experimental](supported only on Windows)
     */
    const char *vfs;
    /** optional encryption cipher
     * as encryption is experimental - experimental_features must have "encryption" in the list
     */
    const char *encryption_cipher;
    /** optional encryption hexkey
     * as encryption is experimental - experimental_features must have "encryption" in the list
     */
    const char *encryption_hexkey;
    /** optional external page codec; callback context must remain valid and thread-safe until destroy is called */
    const zefirdb_page_codec_v1_t *page_codec;
    /** optional bitmask of zefirdb_database_open_flags_t values */
    uint32_t open_flags;
} zefirdb_database_config_t;

/** Setup global database info */
zefirdb_status_code_t zefirdb_setup(
    const zefirdb_config_t *config,
    /** Optional return error parameter (can be null) */
    const char **error_opt_out);

/** Create database holder but do not open it */
zefirdb_status_code_t zefirdb_database_new(
    const zefirdb_database_config_t *config,
    /** reference to pointer which will be set to database instance in case of ZEFIRDB_OK result */
    const zefirdb_database_t **database,
    /** Optional return error parameter (can be null) */
    const char **error_opt_out);

/** Open database
 *  Can return ZEFIRDB_IO result if async_io=true is set
 */
zefirdb_status_code_t zefirdb_database_open(
    const zefirdb_database_t *database,
    /** Optional return error parameter (can be null) */
    const char **error_opt_out);

/** Connect to the database */
zefirdb_status_code_t zefirdb_database_connect(
    const zefirdb_database_t *self,
    /** reference to pointer which will be set to connection instance in case of ZEFIRDB_OK result */
    zefirdb_connection_t **connection,
    /** Optional return error parameter (can be null) */
    const char **error_opt_out);

/** Set busy timeout for the connection */
void zefirdb_connection_set_busy_timeout_ms(const zefirdb_connection_t *self, int64_t timeout_ms);

/** Get autocommit state of the connection */
bool zefirdb_connection_get_autocommit(const zefirdb_connection_t *self);

/** Get last insert rowid for the connection or 0 if no inserts happened before */
int64_t zefirdb_connection_last_insert_rowid(const zefirdb_connection_t *self);


/** Register or replace a per-connection managed scalar function. */
zefirdb_status_code_t zefirdb_connection_register_scalar_function(
    const zefirdb_connection_t *self,
    const char *name,
    int32_t argc,
    bool deterministic,
    uintptr_t context,
    zefirdb_scalar_function_t callback,
    zefirdb_context_destructor_t context_destructor,
    zefirdb_value_destructor_t value_destructor,
    const char **error_opt_out);

/** Register or replace a per-connection managed aggregate function. */
zefirdb_status_code_t zefirdb_connection_register_aggregate_function(
    const zefirdb_connection_t *self,
    const char *name,
    int32_t argc,
    uintptr_t context,
    zefirdb_aggregate_init_function_t init,
    zefirdb_aggregate_step_function_t step,
    zefirdb_aggregate_final_function_t finalize,
    zefirdb_context_destructor_t context_destructor,
    zefirdb_context_destructor_t aggregate_destructor,
    zefirdb_value_destructor_t value_destructor,
    const char **error_opt_out);

/** Unregister a per-connection managed scalar or aggregate function. */
zefirdb_status_code_t zefirdb_connection_unregister_function(
    const zefirdb_connection_t *self,
    const char *name,
    const char **error_opt_out);

/** Register or replace a per-connection managed collation. */
zefirdb_status_code_t zefirdb_connection_register_collation(
    const zefirdb_connection_t *self,
    const char *name,
    uintptr_t context,
    zefirdb_collation_function_t callback,
    zefirdb_context_destructor_t context_destructor,
    const char **error_opt_out);

/** Unregister a per-connection managed collation. */
zefirdb_status_code_t zefirdb_connection_unregister_collation(
    const zefirdb_connection_t *self,
    const char *name,
    const char **error_opt_out);

/** Enable or disable SQL load_extension() for this connection. */
zefirdb_status_code_t zefirdb_connection_enable_load_extension(
    const zefirdb_connection_t *self,
    bool enabled,
    const char **error_opt_out);

/** Load an extension library on this connection using ZefirDB's native extension loader. */
zefirdb_status_code_t zefirdb_connection_load_extension(
    const zefirdb_connection_t *self,
    const char *path,
    const char **error_opt_out);

/** Prepare single statement in a connection */
zefirdb_status_code_t
zefirdb_connection_prepare_single(
    const zefirdb_connection_t *self,
    /* zero-terminated C string */
    const char *sql,
    /** reference to pointer which will be set to statement instance in case of ZEFIRDB_OK result */
    zefirdb_statement_t **statement,
    /** Optional return error parameter (can be null) */
    const char **error_opt_out);

/** Prepare first statement in a string containing multiple statements in a connection */
zefirdb_status_code_t
zefirdb_connection_prepare_first(
    const zefirdb_connection_t *self,
    /* zero-terminated C string */
    const char *sql,
    /** reference to pointer which will be set to statement instance in case of ZEFIRDB_OK result; can be null if no statements can be parsed from the input string */
    zefirdb_statement_t **statement,
    /** offset in the sql string right after the parsed statement */
    size_t *tail_idx,
    /** Optional return error parameter (can be null) */
    const char **error_opt_out);

/** close the connection preventing any further operations executed over it
 * caller still need to call deinit method to reclaim memory from the instance holding connection
 * SAFETY: caller must guarantee that no ongoing operations are running over connection before calling zefirdb_connection_close(...) method
 */
zefirdb_status_code_t zefirdb_connection_close(
    const zefirdb_connection_t *self,
    /** Optional return error parameter (can be null) */
    const char **error_opt_out);

/** Execute single statement
 * execute returns ZEFIRDB_DONE if execution completed
 * execute returns ZEFIRDB_IO if async_io was set and execution needs IO in order to make progress
 */
zefirdb_status_code_t zefirdb_statement_execute(
    const zefirdb_statement_t *self,
    uint64_t *rows_changes,
    /** Optional return error parameter (can be null) */
    const char **error_opt_out);

/** Step statement execution once
 * Returns ZEFIRDB_DONE if execution finished
 * Returns ZEFIRDB_ROW if execution generated the row (row values can be inspected with corresponding statement methods)
 * Returns ZEFIRDB_IO if async_io was set and statement needs to execute IO to make progress
 */
zefirdb_status_code_t zefirdb_statement_step(const zefirdb_statement_t *self, const char **error_opt_out);

/** Execute one iteration of underlying IO backend after ZEFIRDB_IO status code
 * This function either return some ERROR status or ZEFIRDB_OK
 */
zefirdb_status_code_t zefirdb_statement_run_io(const zefirdb_statement_t *self, const char **error_opt_out);

/** Reset a statement
 * This method must be called in order to cleanup statement resources and prepare it for re-execution
 * Any pending execution will be aborted - be careful and in certain cases ensure that zefirdb_statement_finalize called before zefirdb_statement_reset
 */
zefirdb_status_code_t zefirdb_statement_reset(const zefirdb_statement_t *self, const char **error_opt_out);

/** Finalize a statement
 * finalize returns ZEFIRDB_DONE if finalization completed
 * This method must be called in the end of statement execution (either successfull or not)
 */
zefirdb_status_code_t zefirdb_statement_finalize(const zefirdb_statement_t *self, const char **error_opt_out);

/** return amount of row modifications (insert/delete operations) made by the most recent executed statement */
int64_t zefirdb_statement_n_change(const zefirdb_statement_t *self);

/** Get column count */
int64_t zefirdb_statement_column_count(const zefirdb_statement_t *self);

/** Get the column name at the index
 * C string allocated by ZefirDB must be freed after the usage with corresponding zefirdb_str_deinit(...) method
 */
const char *zefirdb_statement_column_name(const zefirdb_statement_t *self, size_t index);

/** Get the column declared type at the index (e.g. "INTEGER", "TEXT", "DATETIME", etc.)
 * Returns NULL if the column type is not available.
 * C string allocated by ZefirDB must be freed after the usage with corresponding zefirdb_str_deinit(...) method
 */
const char *zefirdb_statement_column_decltype(const zefirdb_statement_t *self, size_t index);

/** Get the row value at the the index for a current statement state
 * SAFETY: returned pointers will be valid only until next invocation of statement operation (step, finalize, reset, etc)
 * Caller must make sure that any non-owning memory is copied appropriated if it will be used for longer lifetime
 */
zefirdb_type_t zefirdb_statement_row_value_kind(const zefirdb_statement_t *self, size_t index);
/* Get amount of bytes in the BLOB or TEXT values
 * Return -1 for other kinds
 */
int64_t zefirdb_statement_row_value_bytes_count(const zefirdb_statement_t *self, size_t index);
/* Get pointer to the start of the slice  for BLOB or TEXT values
 * Return NULL for other kinds
 */
const char *zefirdb_statement_row_value_bytes_ptr(const zefirdb_statement_t *self, size_t index);
/* Return value of INTEGER kind
 * Return 0 for other kinds
 */
int64_t zefirdb_statement_row_value_int(const zefirdb_statement_t *self, size_t index);
/* Return value of REAL kind
 * Return 0 for other kinds
 */
double zefirdb_statement_row_value_double(const zefirdb_statement_t *self, size_t index);

/** Return named argument position in a statement
    Return positive integer with 1-indexed position if named parameter was found
    Return -1 if parameter was not found
*/
int64_t zefirdb_statement_named_position(
    const zefirdb_statement_t *self,
    /* zero-terminated C string */
    const char *name);

/** Return parameters count for the statement
 * -1 if pointer is invalid
 */
int64_t
zefirdb_statement_parameters_count(const zefirdb_statement_t *self);

/** Return the name of the parameter at 1-based index, including the SQL prefix.
Returns NULL for positional-only parameters or out-of-range indices.
The caller must free the returned string with zefirdb_str_deinit.
*/
const char *
zefirdb_statement_parameter_name(const zefirdb_statement_t *self, int64_t index);

/** Bind a positional argument to a statement */
zefirdb_status_code_t
zefirdb_statement_bind_positional_null(const zefirdb_statement_t *self, size_t position);
zefirdb_status_code_t
zefirdb_statement_bind_positional_int(const zefirdb_statement_t *self, size_t position, int64_t value);
zefirdb_status_code_t
zefirdb_statement_bind_positional_double(const zefirdb_statement_t *self, size_t position, double value);
zefirdb_status_code_t
zefirdb_statement_bind_positional_blob(
    const zefirdb_statement_t *self,
    size_t position,
    /* pointer to the start of BLOB slice */
    const char *ptr,
    /* length of BLOB slice */
    size_t len);
zefirdb_status_code_t
zefirdb_statement_bind_positional_text(
    const zefirdb_statement_t *self,
    size_t position,
    /* pointer to the start of TEXT slice */
    const char *ptr,
    /* length of TEXT slice */
    size_t len);

/** Deallocate C string allocated by ZefirDB */
void zefirdb_str_deinit(const char *self);
/** Deallocate and close a database
 * SAFETY: caller must ensure that no other code can concurrently or later call methods over deinited database
 */
void zefirdb_database_deinit(const zefirdb_database_t *self);
/** Deallocate and close a connection
 * SAFETY: caller must ensure that no other code can concurrently or later call methods over deinited connection
 */
void zefirdb_connection_deinit(const zefirdb_connection_t *self);
/** Deallocate and close a statement
 * SAFETY: caller must ensure that no other code can concurrently or later call methods over deinited statement
 */
void zefirdb_statement_deinit(const zefirdb_statement_t *self);

#endif /* ZEFIRDB_H */
