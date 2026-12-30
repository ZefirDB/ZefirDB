#![allow(clippy::not_unsafe_ptr_arg_deref)]

use std::time::Duration;

use zefirdb_core::{types::AsValueRef, types::Text, IOResult};
use zefirdb_sdk_kit_macros::signature;

use crate::rsapi::{
    self, bytes_from_slice, c_string_to_str, str_from_c_str, str_from_slice, str_to_c_string,
    ZefirConnection, ZefirDatabase, ZefirStatement,
};

pub mod c {
    #![allow(non_upper_case_globals)]
    #![allow(non_camel_case_types)]
    #![allow(non_snake_case)]
    #![allow(dead_code)]

    include!("bindings.rs");
}

pub static PKG_VERSION_C: &[u8] = concat!(env!("CARGO_PKG_VERSION"), "\0").as_bytes();

type CScalarFunction = unsafe extern "C" fn(
    usize,
    i32,
    *const c::zefirdb_value_t,
    c::zefirdb_context_destructor_t,
    c::zefirdb_value_destructor_t,
) -> c::zefirdb_value_t;
type CValueDestructor = unsafe extern "C" fn(*mut c::zefirdb_value_t);
type CInitAggFunction = unsafe extern "C" fn(usize) -> *mut c::zefirdb_agg_ctx_t;
type CStepFunction = unsafe extern "C" fn(
    usize,
    *mut c::zefirdb_agg_ctx_t,
    i32,
    *const c::zefirdb_value_t,
) -> c::zefirdb_value_t;
type CFinalizeFunction =
    unsafe extern "C" fn(usize, *mut c::zefirdb_agg_ctx_t) -> c::zefirdb_value_t;

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_version() -> *const std::ffi::c_char {
    PKG_VERSION_C.as_ptr() as *const std::ffi::c_char
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_setup(
    config: *const c::zefirdb_config_t,
    error_opt_out: *mut *const std::ffi::c_char,
) -> c::zefirdb_status_code_t {
    let config = match unsafe { rsapi::ZefirSetupConfig::from_capi(config) } {
        Ok(config) => config,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };
    match rsapi::zefirdb_setup(config) {
        Ok(()) => c::zefirdb_status_code_t::ZEFIRDB_OK,
        Err(err) => unsafe { err.to_capi(error_opt_out) },
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_database_new(
    config: *const c::zefirdb_database_config_t,
    database: *mut *const c::zefirdb_database_t,
    error_opt_out: *mut *const std::ffi::c_char,
) -> c::zefirdb_status_code_t {
    let config = match unsafe { rsapi::ZefirDatabaseConfig::from_capi(config) } {
        Ok(config) => config,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };
    unsafe { *database = rsapi::ZefirDatabase::new(config).to_capi() };
    c::zefirdb_status_code_t::ZEFIRDB_OK
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_database_open(
    database: *const c::zefirdb_database_t,
    error_opt_out: *mut *const std::ffi::c_char,
) -> c::zefirdb_status_code_t {
    let database = match unsafe { ZefirDatabase::ref_from_capi(database) } {
        Ok(database) => database,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };
    match database.open() {
        Ok(IOResult::Done(..)) => c::zefirdb_status_code_t::ZEFIRDB_OK,
        Ok(IOResult::IO(..)) => c::zefirdb_status_code_t::ZEFIRDB_IO,
        Err(err) => unsafe { err.to_capi(error_opt_out) },
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_database_connect(
    database: *const c::zefirdb_database_t,
    connection: *mut *mut c::zefirdb_connection_t,
    error_opt_out: *mut *const std::ffi::c_char,
) -> c::zefirdb_status_code_t {
    let database = match unsafe { ZefirDatabase::ref_from_capi(database) } {
        Ok(database) => database,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };
    match database.connect() {
        Ok(conn) => {
            unsafe { *connection = conn.to_capi() };
            c::zefirdb_status_code_t::ZEFIRDB_OK
        }
        Err(err) => unsafe { err.to_capi(error_opt_out) },
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_connection_set_busy_timeout_ms(
    connection: *const c::zefirdb_connection_t,
    timeout_ms: i64,
) {
    if timeout_ms < 0 {
        return;
    }
    if let Ok(connection) = unsafe { ZefirConnection::ref_from_capi(connection) } {
        connection.set_busy_timeout(Duration::from_millis(timeout_ms as u64));
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_connection_get_autocommit(
    connection: *const c::zefirdb_connection_t,
) -> bool {
    match unsafe { ZefirConnection::ref_from_capi(connection) } {
        Ok(connection) => connection.get_auto_commit(),
        Err(_) => false,
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_connection_last_insert_rowid(
    connection: *const c::zefirdb_connection_t,
) -> i64 {
    match unsafe { ZefirConnection::ref_from_capi(connection) } {
        Ok(connection) => connection.last_insert_rowid(),
        Err(_) => 0,
    }
}

/// # Safety
/// All pointers must be valid according to `zefirdb.h`; callback function pointers must use the declared C ABI.
#[no_mangle]
#[signature(c)]
pub unsafe extern "C" fn zefirdb_connection_register_scalar_function(
    connection: *const c::zefirdb_connection_t,
    name: *const std::ffi::c_char,
    argc: i32,
    deterministic: bool,
    context: usize,
    callback: c::zefirdb_scalar_function_t,
    context_destructor: c::zefirdb_context_destructor_t,
    value_destructor: c::zefirdb_value_destructor_t,
    error_opt_out: *mut *const std::ffi::c_char,
) -> c::zefirdb_status_code_t {
    let callback = match callback {
        Some(callback) => {
            std::mem::transmute::<CScalarFunction, zefirdb_ext::ScalarFunction>(callback)
        }
        None => {
            return unsafe {
                rsapi::ZefirDBError::Misuse(
                    "expected scalar callback, got null pointer".to_string(),
                )
                .to_capi(error_opt_out)
            };
        }
    };
    let value_destructor = value_destructor.map(|destructor| {
        std::mem::transmute::<CValueDestructor, zefirdb_ext::ValueDestructor>(destructor)
    });
    let name = match unsafe { str_from_c_str(name) } {
        Ok(name) => name,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };
    let connection = match unsafe { ZefirConnection::ref_from_capi(connection) } {
        Ok(connection) => connection,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };

    match connection.register_external_scalar_function(
        name.to_string(),
        argc,
        deterministic,
        context,
        callback,
        context_destructor,
        value_destructor,
    ) {
        Ok(()) => c::zefirdb_status_code_t::ZEFIRDB_OK,
        Err(err) => unsafe { err.to_capi(error_opt_out) },
    }
}

/// # Safety
/// All pointers must be valid according to `zefirdb.h`; callback function pointers must use the declared C ABI.
#[no_mangle]
#[signature(c)]
pub unsafe extern "C" fn zefirdb_connection_register_aggregate_function(
    connection: *const c::zefirdb_connection_t,
    name: *const std::ffi::c_char,
    argc: i32,
    context: usize,
    init: c::zefirdb_aggregate_init_function_t,
    step: c::zefirdb_aggregate_step_function_t,
    finalize: c::zefirdb_aggregate_final_function_t,
    context_destructor: c::zefirdb_context_destructor_t,
    aggregate_destructor: c::zefirdb_context_destructor_t,
    value_destructor: c::zefirdb_value_destructor_t,
    error_opt_out: *mut *const std::ffi::c_char,
) -> c::zefirdb_status_code_t {
    let (init, step, finalize) = match (init, step, finalize) {
        (Some(init), Some(step), Some(finalize)) => (
            std::mem::transmute::<CInitAggFunction, zefirdb_ext::InitAggFunction>(init),
            std::mem::transmute::<CStepFunction, zefirdb_ext::StepFunction>(step),
            std::mem::transmute::<CFinalizeFunction, zefirdb_ext::FinalizeFunction>(finalize),
        ),
        _ => {
            return unsafe {
                rsapi::ZefirDBError::Misuse(
                    "expected aggregate callbacks, got null pointer".to_string(),
                )
                .to_capi(error_opt_out)
            };
        }
    };
    let value_destructor = value_destructor.map(|destructor| {
        std::mem::transmute::<CValueDestructor, zefirdb_ext::ValueDestructor>(destructor)
    });
    let name = match unsafe { str_from_c_str(name) } {
        Ok(name) => name,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };
    let connection = match unsafe { ZefirConnection::ref_from_capi(connection) } {
        Ok(connection) => connection,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };

    match connection.register_external_aggregate_function(
        name.to_string(),
        argc,
        context,
        init,
        step,
        finalize,
        context_destructor,
        aggregate_destructor,
        value_destructor,
    ) {
        Ok(()) => c::zefirdb_status_code_t::ZEFIRDB_OK,
        Err(err) => unsafe { err.to_capi(error_opt_out) },
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_connection_unregister_function(
    connection: *const c::zefirdb_connection_t,
    name: *const std::ffi::c_char,
    error_opt_out: *mut *const std::ffi::c_char,
) -> c::zefirdb_status_code_t {
    let name = match unsafe { str_from_c_str(name) } {
        Ok(name) => name,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };
    let connection = match unsafe { ZefirConnection::ref_from_capi(connection) } {
        Ok(connection) => connection,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };

    match connection.unregister_external_function(name) {
        Ok(()) => c::zefirdb_status_code_t::ZEFIRDB_OK,
        Err(err) => unsafe { err.to_capi(error_opt_out) },
    }
}

/// # Safety
/// All pointers must be valid according to `zefirdb.h`; callback function pointers must use the declared C ABI.
#[no_mangle]
#[signature(c)]
pub unsafe extern "C" fn zefirdb_connection_register_collation(
    connection: *const c::zefirdb_connection_t,
    name: *const std::ffi::c_char,
    context: usize,
    callback: c::zefirdb_collation_function_t,
    context_destructor: c::zefirdb_context_destructor_t,
    error_opt_out: *mut *const std::ffi::c_char,
) -> c::zefirdb_status_code_t {
    let callback = match callback {
        Some(callback) => callback,
        None => {
            return unsafe {
                rsapi::ZefirDBError::Misuse(
                    "expected collation callback, got null pointer".to_string(),
                )
                .to_capi(error_opt_out)
            };
        }
    };
    let name = match unsafe { str_from_c_str(name) } {
        Ok(name) => name,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };
    let connection = match unsafe { ZefirConnection::ref_from_capi(connection) } {
        Ok(connection) => connection,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };

    connection.register_external_collation(name.to_string(), context, callback, context_destructor);
    c::zefirdb_status_code_t::ZEFIRDB_OK
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_connection_unregister_collation(
    connection: *const c::zefirdb_connection_t,
    name: *const std::ffi::c_char,
    error_opt_out: *mut *const std::ffi::c_char,
) -> c::zefirdb_status_code_t {
    let name = match unsafe { str_from_c_str(name) } {
        Ok(name) => name,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };
    let connection = match unsafe { ZefirConnection::ref_from_capi(connection) } {
        Ok(connection) => connection,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };

    connection.unregister_external_collation(name);
    c::zefirdb_status_code_t::ZEFIRDB_OK
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_connection_enable_load_extension(
    connection: *const c::zefirdb_connection_t,
    enabled: bool,
    error_opt_out: *mut *const std::ffi::c_char,
) -> c::zefirdb_status_code_t {
    let connection = match unsafe { ZefirConnection::ref_from_capi(connection) } {
        Ok(connection) => connection,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };

    connection.set_load_extension_enabled(enabled);
    c::zefirdb_status_code_t::ZEFIRDB_OK
}

#[cfg(not(target_family = "wasm"))]
#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_connection_load_extension(
    connection: *const c::zefirdb_connection_t,
    path: *const std::ffi::c_char,
    error_opt_out: *mut *const std::ffi::c_char,
) -> c::zefirdb_status_code_t {
    let path = match unsafe { str_from_c_str(path) } {
        Ok(path) => path,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };
    let connection = match unsafe { ZefirConnection::ref_from_capi(connection) } {
        Ok(connection) => connection,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };

    match connection.load_extension(path) {
        Ok(()) => c::zefirdb_status_code_t::ZEFIRDB_OK,
        Err(err) => unsafe { err.to_capi(error_opt_out) },
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_connection_prepare_single(
    connection: *const c::zefirdb_connection_t,
    sql: *const std::ffi::c_char,
    statement: *mut *mut c::zefirdb_statement_t,
    error_opt_out: *mut *const std::ffi::c_char,
) -> c::zefirdb_status_code_t {
    let sql = match unsafe { str_from_c_str(sql) } {
        Ok(sql) => sql,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };
    let connection = match unsafe { ZefirConnection::ref_from_capi(connection) } {
        Ok(connection) => connection,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };

    match connection.prepare_single(sql) {
        Ok(stmt) => {
            unsafe { *statement = stmt.to_capi() };
            c::zefirdb_status_code_t::ZEFIRDB_OK
        }
        Err(err) => unsafe { err.to_capi(error_opt_out) },
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_connection_prepare_first(
    connection: *const c::zefirdb_connection_t,
    sql: *const std::ffi::c_char,
    statement: *mut *mut c::zefirdb_statement_t,
    tail_idx: *mut usize,
    error_opt_out: *mut *const std::ffi::c_char,
) -> c::zefirdb_status_code_t {
    let sql = match unsafe { str_from_c_str(sql) } {
        Ok(sql) => sql,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };
    let connection = match unsafe { ZefirConnection::ref_from_capi(connection) } {
        Ok(connection) => connection,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };
    match connection.prepare_first(sql) {
        Ok(Some((stmt, tail))) => {
            unsafe {
                *statement = stmt.to_capi();
                *tail_idx = tail;
            };
            c::zefirdb_status_code_t::ZEFIRDB_OK
        }
        Ok(None) => {
            unsafe {
                *statement = std::ptr::null_mut();
            }
            c::zefirdb_status_code_t::ZEFIRDB_OK
        }
        Err(err) => unsafe { err.to_capi(error_opt_out) },
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_connection_close(
    connection: *const c::zefirdb_connection_t,
    error_opt_out: *mut *const std::ffi::c_char,
) -> c::zefirdb_status_code_t {
    let connection = match unsafe { ZefirConnection::ref_from_capi(connection) } {
        Ok(connection) => connection,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };
    match connection.close() {
        Ok(()) => c::zefirdb_status_code_t::ZEFIRDB_OK,
        Err(err) => unsafe { err.to_capi(error_opt_out) },
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_run_io(
    statement: *const c::zefirdb_statement_t,
    error_opt_out: *mut *const std::ffi::c_char,
) -> c::zefirdb_status_code_t {
    let statement = match unsafe { ZefirStatement::ref_from_capi(statement) } {
        Ok(statement) => statement,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };
    match statement.run_io() {
        Ok(()) => c::zefirdb_status_code_t::ZEFIRDB_OK,
        Err(err) => unsafe { err.to_capi(error_opt_out) },
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_execute(
    statement: *const c::zefirdb_statement_t,
    rows_changed: *mut u64,
    error_opt_out: *mut *const std::ffi::c_char,
) -> c::zefirdb_status_code_t {
    let statement = match unsafe { ZefirStatement::ref_from_capi(statement) } {
        Ok(statement) => statement,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };
    match statement.execute(None) {
        Ok(result) => {
            if !rows_changed.is_null() {
                unsafe { *rows_changed = result.rows_changed };
            }
            result.status.to_capi()
        }
        Err(err) => unsafe { err.to_capi(error_opt_out) },
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_step(
    statement: *const c::zefirdb_statement_t,
    error_opt_out: *mut *const std::ffi::c_char,
) -> c::zefirdb_status_code_t {
    let statement = match unsafe { ZefirStatement::ref_from_capi(statement) } {
        Ok(statement) => statement,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };
    match statement.step(None) {
        Ok(status) => status.to_capi(),
        Err(err) => unsafe { err.to_capi(error_opt_out) },
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_reset(
    statement: *const c::zefirdb_statement_t,
    error_opt_out: *mut *const std::ffi::c_char,
) -> c::zefirdb_status_code_t {
    let statement = match unsafe { ZefirStatement::ref_from_capi(statement) } {
        Ok(statement) => statement,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };
    match statement.reset() {
        Ok(()) => c::zefirdb_status_code_t::ZEFIRDB_OK,
        Err(err) => unsafe { err.to_capi(error_opt_out) },
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_finalize(
    statement: *const c::zefirdb_statement_t,
    error_opt_out: *mut *const std::ffi::c_char,
) -> c::zefirdb_status_code_t {
    let statement = match unsafe { ZefirStatement::ref_from_capi(statement) } {
        Ok(statement) => statement,
        Err(err) => return unsafe { err.to_capi(error_opt_out) },
    };
    match statement.finalize(None) {
        Ok(status) => status.to_capi(),
        Err(err) => unsafe { err.to_capi(error_opt_out) },
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_n_change(statement: *const c::zefirdb_statement_t) -> i64 {
    let statement = match unsafe { ZefirStatement::ref_from_capi(statement) } {
        Ok(statement) => statement,
        Err(_) => return 0,
    };
    statement.n_change()
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_column_name(
    statement: *const c::zefirdb_statement_t,
    index: usize,
) -> *const std::ffi::c_char {
    let statement = match unsafe { ZefirStatement::ref_from_capi(statement) } {
        Ok(statement) => statement,
        Err(_) => return std::ptr::null(),
    };
    let column = match statement.column_name(index) {
        Ok(column) => column.to_string(),
        Err(_) => return std::ptr::null(),
    };
    str_to_c_string(&column)
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_column_count(statement: *const c::zefirdb_statement_t) -> i64 {
    let statement = match unsafe { ZefirStatement::ref_from_capi(statement) } {
        Ok(statement) => statement,
        Err(_) => return -1,
    };
    statement.column_count() as i64
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_column_decltype(
    statement: *const c::zefirdb_statement_t,
    index: usize,
) -> *const std::ffi::c_char {
    let statement = match unsafe { ZefirStatement::ref_from_capi(statement) } {
        Ok(statement) => statement,
        Err(_) => return std::ptr::null(),
    };
    match statement.column_decltype(index) {
        Some(decltype) => str_to_c_string(&decltype),
        None => std::ptr::null(),
    }
}

/// Lock the statement handle and get a ValueRef for the given row index.
/// Returns None if the statement is null, finalized, has no row, or index is out of bounds.
/// The returned MutexGuard must be kept alive for the duration of ValueRef use.
macro_rules! with_row_value {
    ($statement:expr, $index:expr, $default:expr, $body:expr) => {{
        let statement = match unsafe { ZefirStatement::ref_from_capi($statement) } {
            Ok(s) => s,
            Err(_) => return $default,
        };
        let handle = statement.handle.lock().unwrap();
        let Some(stmt) = handle.as_ref() else {
            return $default;
        };
        let Some(row) = stmt.row() else {
            return $default;
        };
        if $index >= row.len() {
            return $default;
        }
        let value_ref = row.get_value($index).as_value_ref();
        #[allow(clippy::redundant_closure_call)]
        ($body)(value_ref)
    }};
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_row_value_kind(
    statement: *const c::zefirdb_statement_t,
    index: usize,
) -> c::zefirdb_type_t {
    with_row_value!(
        statement,
        index,
        c::zefirdb_type_t::ZEFIRDB_TYPE_UNKNOWN,
        |value_ref: zefirdb_core::ValueRef| {
            match value_ref {
                zefirdb_core::ValueRef::Null => c::zefirdb_type_t::ZEFIRDB_TYPE_NULL,
                zefirdb_core::ValueRef::Numeric(zefirdb_core::Numeric::Integer(..)) => {
                    c::zefirdb_type_t::ZEFIRDB_TYPE_INTEGER
                }
                zefirdb_core::ValueRef::Numeric(zefirdb_core::Numeric::Float(..)) => {
                    c::zefirdb_type_t::ZEFIRDB_TYPE_REAL
                }
                zefirdb_core::ValueRef::Text(..) => c::zefirdb_type_t::ZEFIRDB_TYPE_TEXT,
                zefirdb_core::ValueRef::Blob(..) => c::zefirdb_type_t::ZEFIRDB_TYPE_BLOB,
            }
        }
    )
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_row_value_bytes_count(
    statement: *const c::zefirdb_statement_t,
    index: usize,
) -> i64 {
    with_row_value!(statement, index, -1, |value_ref: zefirdb_core::ValueRef| {
        match value_ref {
            zefirdb_core::ValueRef::Text(text) => text.len() as i64,
            zefirdb_core::ValueRef::Blob(blob) => blob.len() as i64,
            _ => -1,
        }
    })
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_row_value_bytes_ptr(
    statement: *const c::zefirdb_statement_t,
    index: usize,
) -> *const std::ffi::c_char {
    with_row_value!(
        statement,
        index,
        std::ptr::null(),
        |value_ref: zefirdb_core::ValueRef| {
            match value_ref {
                zefirdb_core::ValueRef::Text(text) => {
                    text.as_bytes().as_ptr() as *const std::ffi::c_char
                }
                zefirdb_core::ValueRef::Blob(blob) => blob.as_ptr() as *const std::ffi::c_char,
                _ => std::ptr::null(),
            }
        }
    )
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_row_value_int(
    statement: *const c::zefirdb_statement_t,
    index: usize,
) -> i64 {
    with_row_value!(statement, index, 0, |value_ref: zefirdb_core::ValueRef| {
        match value_ref {
            zefirdb_core::ValueRef::Numeric(zefirdb_core::Numeric::Integer(value)) => value,
            _ => 0,
        }
    })
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_row_value_double(
    statement: *const c::zefirdb_statement_t,
    index: usize,
) -> f64 {
    with_row_value!(
        statement,
        index,
        0.0,
        |value_ref: zefirdb_core::ValueRef| {
            match value_ref {
                zefirdb_core::ValueRef::Numeric(zefirdb_core::Numeric::Float(value)) => {
                    f64::from(value)
                }
                _ => 0.0,
            }
        }
    )
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_named_position(
    statement: *const c::zefirdb_statement_t,
    name: *const std::ffi::c_char,
) -> i64 {
    let statement = match unsafe { ZefirStatement::ref_from_capi(statement) } {
        Ok(statement) => statement,
        Err(_) => return -1,
    };
    let name = match unsafe { str_from_c_str(name) } {
        Ok(name) => name,
        Err(_) => return -1,
    };
    match statement.named_position(name) {
        Ok(position) => position as i64,
        Err(_) => -1,
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_parameters_count(
    statement: *const c::zefirdb_statement_t,
) -> i64 {
    let statement = match unsafe { ZefirStatement::ref_from_capi(statement) } {
        Ok(statement) => statement,
        Err(_) => return -1,
    };
    statement.parameters_count() as i64
}

/// Return the name of the parameter at 1-based `index`, including the SQL
/// prefix (e.g. `:name`, `@name`, `$name`). Returns NULL for positional-only
/// parameters or out-of-range indices. The caller must free the returned
/// string with `zefirdb_str_deinit`.
#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_parameter_name(
    statement: *const c::zefirdb_statement_t,
    index: i64,
) -> *const std::ffi::c_char {
    if index <= 0 {
        return std::ptr::null();
    }
    let statement = match unsafe { ZefirStatement::ref_from_capi(statement) } {
        Ok(statement) => statement,
        Err(_) => return std::ptr::null(),
    };
    match statement.parameter_name(index as usize) {
        Some(name) => str_to_c_string(&name),
        None => std::ptr::null(),
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_bind_positional_null(
    statement: *const c::zefirdb_statement_t,
    position: usize,
) -> c::zefirdb_status_code_t {
    let statement = match unsafe { ZefirStatement::ref_from_capi(statement) } {
        Ok(statement) => statement,
        Err(err) => return unsafe { err.to_capi(std::ptr::null_mut()) },
    };
    match statement.bind_positional(position, zefirdb_core::Value::Null) {
        Ok(()) => c::zefirdb_status_code_t::ZEFIRDB_OK,
        Err(err) => unsafe { err.to_capi(std::ptr::null_mut()) },
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_bind_positional_int(
    statement: *const c::zefirdb_statement_t,
    position: usize,
    value: i64,
) -> c::zefirdb_status_code_t {
    let statement = match unsafe { ZefirStatement::ref_from_capi(statement) } {
        Ok(statement) => statement,
        Err(err) => return unsafe { err.to_capi(std::ptr::null_mut()) },
    };
    match statement.bind_positional(position, zefirdb_core::Value::from_i64(value)) {
        Ok(()) => c::zefirdb_status_code_t::ZEFIRDB_OK,
        Err(err) => unsafe { err.to_capi(std::ptr::null_mut()) },
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_bind_positional_double(
    statement: *const c::zefirdb_statement_t,
    position: usize,
    value: f64,
) -> c::zefirdb_status_code_t {
    let statement = match unsafe { ZefirStatement::ref_from_capi(statement) } {
        Ok(statement) => statement,
        Err(err) => return unsafe { err.to_capi(std::ptr::null_mut()) },
    };
    match statement.bind_positional(position, zefirdb_core::Value::from_f64(value)) {
        Ok(()) => c::zefirdb_status_code_t::ZEFIRDB_OK,
        Err(err) => unsafe { err.to_capi(std::ptr::null_mut()) },
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_bind_positional_text(
    statement: *const c::zefirdb_statement_t,
    position: usize,
    ptr: *const std::ffi::c_char,
    len: usize,
) -> c::zefirdb_status_code_t {
    let statement = match unsafe { ZefirStatement::ref_from_capi(statement) } {
        Ok(statement) => statement,
        Err(err) => return unsafe { err.to_capi(std::ptr::null_mut()) },
    };
    let text = match unsafe { str_from_slice(ptr, len) } {
        Ok(text) => text,
        Err(err) => return unsafe { err.to_capi(std::ptr::null_mut()) },
    };
    // we can't guarantee lifetime for the provided text - so we explicitly copy it to the owned string
    match statement.bind_positional(
        position,
        zefirdb_core::Value::Text(Text::new(text.to_string())),
    ) {
        Ok(()) => c::zefirdb_status_code_t::ZEFIRDB_OK,
        Err(err) => unsafe { err.to_capi(std::ptr::null_mut()) },
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_bind_positional_blob(
    statement: *const c::zefirdb_statement_t,
    position: usize,
    ptr: *const std::ffi::c_char,
    len: usize,
) -> c::zefirdb_status_code_t {
    let statement = match unsafe { ZefirStatement::ref_from_capi(statement) } {
        Ok(statement) => statement,
        Err(err) => return unsafe { err.to_capi(std::ptr::null_mut()) },
    };
    let bytes = match unsafe { bytes_from_slice(ptr, len) } {
        Ok(bytes) => bytes,
        Err(err) => return unsafe { err.to_capi(std::ptr::null_mut()) },
    };
    match statement.bind_positional(position, zefirdb_core::Value::Blob(bytes.to_vec())) {
        Ok(()) => c::zefirdb_status_code_t::ZEFIRDB_OK,
        Err(err) => unsafe { err.to_capi(std::ptr::null_mut()) },
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_str_deinit(s: *const std::ffi::c_char) {
    if !s.is_null() {
        drop(c_string_to_str(s));
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_database_deinit(database: *const c::zefirdb_database_t) {
    if !database.is_null() {
        drop(unsafe { ZefirDatabase::arc_from_capi(database) })
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_connection_deinit(connection: *const c::zefirdb_connection_t) {
    if !connection.is_null() {
        drop(unsafe { ZefirConnection::arc_from_capi(connection) })
    }
}

#[no_mangle]
#[signature(c)]
pub extern "C" fn zefirdb_statement_deinit(statement: *const c::zefirdb_statement_t) {
    if !statement.is_null() {
        drop(unsafe { ZefirStatement::box_from_capi(statement) })
    }
}

// used in tests for sdk-kit (db and sync)
pub fn value_from_c_value(stmt: *mut c::zefirdb_statement_t, index: usize) -> zefirdb_core::Value {
    unsafe {
        match zefirdb_statement_row_value_kind(stmt, index) {
            c::zefirdb_type_t::ZEFIRDB_TYPE_UNKNOWN => panic!("unknown value kind"),
            c::zefirdb_type_t::ZEFIRDB_TYPE_NULL => zefirdb_core::Value::Null,
            c::zefirdb_type_t::ZEFIRDB_TYPE_INTEGER => {
                zefirdb_core::Value::from_i64(zefirdb_statement_row_value_int(stmt, index))
            }
            c::zefirdb_type_t::ZEFIRDB_TYPE_REAL => {
                zefirdb_core::Value::from_f64(zefirdb_statement_row_value_double(stmt, index))
            }
            c::zefirdb_type_t::ZEFIRDB_TYPE_TEXT => {
                let ptr = zefirdb_statement_row_value_bytes_ptr(stmt, index);
                let len = zefirdb_statement_row_value_bytes_count(stmt, index);
                assert!(len >= 0);
                let str = str_from_slice(ptr, len as usize).unwrap();
                zefirdb_core::Value::Text(Text::new(str.to_string()))
            }
            c::zefirdb_type_t::ZEFIRDB_TYPE_BLOB => {
                let ptr = zefirdb_statement_row_value_bytes_ptr(stmt, index);
                let len = zefirdb_statement_row_value_bytes_count(stmt, index);
                assert!(len >= 0);
                let slice = bytes_from_slice(ptr, len as usize).unwrap();
                zefirdb_core::Value::Blob(slice.to_vec())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::{CStr, CString};

    use zefirdb_core::types::Text;

    use crate::capi::{
        c::{
            self, zefirdb_connection_deinit, zefirdb_connection_prepare_single,
            zefirdb_database_connect, zefirdb_database_deinit, zefirdb_database_new,
            zefirdb_database_open, zefirdb_setup, zefirdb_statement_bind_positional_blob,
            zefirdb_statement_bind_positional_double, zefirdb_statement_bind_positional_int,
            zefirdb_statement_bind_positional_null, zefirdb_statement_bind_positional_text,
            zefirdb_statement_column_count, zefirdb_statement_deinit, zefirdb_statement_execute,
            zefirdb_statement_n_change, zefirdb_statement_named_position,
            zefirdb_statement_parameters_count, zefirdb_statement_run_io, zefirdb_statement_step,
            zefirdb_status_code_t, zefirdb_str_deinit, zefirdb_version,
        },
        value_from_c_value,
    };

    extern "C" fn logger(log: *const c::zefirdb_log_t) {
        println!("log: {:?}", unsafe {
            std::ffi::CStr::from_ptr((*log).message)
        });
    }

    #[test]
    pub fn test_version() {
        unsafe {
            let version = CStr::from_ptr(zefirdb_version()).to_str().unwrap();
            println!("{version}");
            assert_eq!(version, env!("CARGO_PKG_VERSION"));
        }
    }

    #[test]
    pub fn test_db_setup() {
        unsafe {
            let config = c::zefirdb_config_t {
                logger: Some(logger),
                log_level: c"debug".as_ptr(),
            };
            zefirdb_setup(&config, std::ptr::null_mut());
        }
    }

    #[test]
    pub fn test_db_init() {
        unsafe {
            let path = CString::new(":memory:").unwrap();
            let config = c::zefirdb_database_config_t {
                path: path.as_ptr(),
                ..Default::default()
            };
            let mut db = std::ptr::null();
            let status = zefirdb_database_new(&config, &mut db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let status = zefirdb_database_open(db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            zefirdb_database_deinit(db);
        }
    }

    #[test]
    pub fn test_db_error() {
        unsafe {
            let path = CString::new("not/existing/path").unwrap();
            let config = c::zefirdb_database_config_t {
                path: path.as_ptr(),
                ..Default::default()
            };
            let mut db = std::ptr::null();
            let status = zefirdb_database_new(&config, &mut db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let mut error = std::ptr::null();
            let status = zefirdb_database_open(db, &mut error);

            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_IOERR);
            assert_eq!(
                std::ffi::CStr::from_ptr(error).to_str().unwrap(),
                "I/O error (open): entity not found"
            );
            zefirdb_str_deinit(error);
            zefirdb_database_deinit(db);
        }
    }

    #[test]
    pub fn test_db_conn_init() {
        unsafe {
            let path = CString::new(":memory:").unwrap();
            let config = c::zefirdb_database_config_t {
                path: path.as_ptr(),
                ..Default::default()
            };
            let mut db = std::ptr::null();
            let status = zefirdb_database_new(&config, &mut db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let status = zefirdb_database_open(db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let mut connection = std::ptr::null_mut();
            let status = zefirdb_database_connect(db, &mut connection, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            zefirdb_connection_deinit(connection);
            zefirdb_database_deinit(db);
        }
    }

    #[test]
    pub fn test_db_stmt_prepare() {
        unsafe {
            let path = CString::new(":memory:").unwrap();
            let config = c::zefirdb_database_config_t {
                path: path.as_ptr(),
                ..Default::default()
            };
            let mut db = std::ptr::null();
            let status = zefirdb_database_new(&config, &mut db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let status = zefirdb_database_open(db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let mut connection = std::ptr::null_mut();
            let status = zefirdb_database_connect(db, &mut connection, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let sql = c"SELECT NULL, 2, 2.71, '5', x'06'";
            let mut statement = std::ptr::null_mut();
            let status = zefirdb_connection_prepare_single(
                connection,
                sql.as_ptr(),
                &mut statement,
                std::ptr::null_mut(),
            );
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);
            assert_eq!(zefirdb_statement_n_change(statement), 0);

            zefirdb_statement_deinit(statement);
            zefirdb_connection_deinit(connection);
            zefirdb_database_deinit(db);
        }
    }

    #[test]
    pub fn test_db_stmt_prepare_parse_error() {
        unsafe {
            let path = CString::new(":memory:").unwrap();
            let config = c::zefirdb_database_config_t {
                path: path.as_ptr(),
                ..Default::default()
            };
            let mut db = std::ptr::null();
            let status = zefirdb_database_new(&config, &mut db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let status = zefirdb_database_open(db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let mut connection = std::ptr::null_mut();
            let status = zefirdb_database_connect(db, &mut connection, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let mut error = std::ptr::null();
            let sql = c"SELECT nil";
            let mut statement = std::ptr::null_mut();
            let status = zefirdb_connection_prepare_single(
                connection,
                sql.as_ptr(),
                &mut statement,
                &mut error,
            );
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_ERROR);
            assert_eq!(
                std::ffi::CStr::from_ptr(error).to_str().unwrap(),
                "no such column: nil"
            );

            zefirdb_str_deinit(error);
            zefirdb_connection_deinit(connection);
            zefirdb_database_deinit(db);
        }
    }

    #[test]
    pub fn test_db_stmt_execute() {
        unsafe {
            let path = CString::new(":memory:").unwrap();
            let config = c::zefirdb_database_config_t {
                path: path.as_ptr(),
                ..Default::default()
            };
            let mut db = std::ptr::null();
            let status = zefirdb_database_new(&config, &mut db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let status = zefirdb_database_open(db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let mut connection = std::ptr::null_mut();
            let status = zefirdb_database_connect(db, &mut connection, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let sql = c"CREATE TABLE t(x)";
            let mut statement = std::ptr::null_mut();
            let status = zefirdb_connection_prepare_single(
                connection,
                sql.as_ptr(),
                &mut statement,
                std::ptr::null_mut(),
            );
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            loop {
                let status = zefirdb_statement_execute(
                    statement,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
                if status == zefirdb_status_code_t::ZEFIRDB_DONE {
                    break;
                }
                let status = zefirdb_statement_run_io(statement, std::ptr::null_mut());
                assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_DONE);
            }
            zefirdb_statement_deinit(statement);

            let mut error = std::ptr::null();
            let status = zefirdb_connection_prepare_single(
                connection,
                sql.as_ptr(),
                &mut statement,
                &mut error,
            );
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_ERROR);
            assert_eq!(
                std::ffi::CStr::from_ptr(error).to_str().unwrap(),
                "table t already exists"
            );

            zefirdb_str_deinit(error);

            zefirdb_connection_deinit(connection);
            zefirdb_database_deinit(db);
        }
    }

    #[test]
    pub fn test_db_stmt_insert() {
        unsafe {
            let path = CString::new(":memory:").unwrap();
            let config = c::zefirdb_database_config_t {
                path: path.as_ptr(),
                ..Default::default()
            };
            let mut db = std::ptr::null();
            let status = zefirdb_database_new(&config, &mut db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let status = zefirdb_database_open(db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let mut connection = std::ptr::null_mut();
            let status = zefirdb_database_connect(db, &mut connection, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let ddl = c"CREATE TABLE t(x)";
            let mut statement = std::ptr::null_mut();
            let status = zefirdb_connection_prepare_single(
                connection,
                ddl.as_ptr(),
                &mut statement,
                std::ptr::null_mut(),
            );
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            loop {
                let status = zefirdb_statement_execute(
                    statement,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
                if status == zefirdb_status_code_t::ZEFIRDB_DONE {
                    break;
                }
                let status = zefirdb_statement_run_io(statement, std::ptr::null_mut());
                assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_DONE);
            }
            zefirdb_statement_deinit(statement);

            let dml = c"INSERT INTO t VALUES (1), (2), (3)";
            let mut statement = std::ptr::null_mut();
            let status = zefirdb_connection_prepare_single(
                connection,
                dml.as_ptr(),
                &mut statement,
                std::ptr::null_mut(),
            );
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            loop {
                let status = zefirdb_statement_execute(
                    statement,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
                if status == zefirdb_status_code_t::ZEFIRDB_DONE {
                    break;
                }
                let status = zefirdb_statement_run_io(statement, std::ptr::null_mut());
                assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_DONE);
            }
            assert_eq!(zefirdb_statement_n_change(statement), 3);
            zefirdb_statement_deinit(statement);

            zefirdb_connection_deinit(connection);
            zefirdb_database_deinit(db);
        }
    }

    #[test]
    pub fn test_db_stmt_query() {
        unsafe {
            let path = CString::new(":memory:").unwrap();
            let config = c::zefirdb_database_config_t {
                path: path.as_ptr(),
                ..Default::default()
            };
            let mut db = std::ptr::null();
            let status = zefirdb_database_new(&config, &mut db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let status = zefirdb_database_open(db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let mut connection = std::ptr::null_mut();
            let status = zefirdb_database_connect(db, &mut connection, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let sql = c"SELECT NULL, 2, 2.71, '5', x'06'";
            let mut statement = std::ptr::null_mut();
            let status = zefirdb_connection_prepare_single(
                connection,
                sql.as_ptr(),
                &mut statement,
                std::ptr::null_mut(),
            );
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let columns = zefirdb_statement_column_count(statement);
            assert_eq!(columns, 5);
            let mut collected = Vec::new();
            loop {
                let status = zefirdb_statement_step(statement, std::ptr::null_mut());
                if status == zefirdb_status_code_t::ZEFIRDB_IO {
                    let status = zefirdb_statement_run_io(statement, std::ptr::null_mut());
                    assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);
                    continue;
                }
                if status == zefirdb_status_code_t::ZEFIRDB_DONE {
                    break;
                }
                if status == zefirdb_status_code_t::ZEFIRDB_ROW {
                    for i in 0..columns {
                        collected.push(value_from_c_value(statement, i as usize));
                    }
                    continue;
                }
                panic!("unexpected");
            }

            zefirdb_statement_deinit(statement);
            zefirdb_connection_deinit(connection);
            zefirdb_database_deinit(db);
            assert_eq!(
                collected,
                vec![
                    zefirdb_core::Value::Null,
                    zefirdb_core::Value::from_i64(2),
                    zefirdb_core::Value::from_f64(2.71),
                    zefirdb_core::Value::Text(Text::new("5")),
                    zefirdb_core::Value::Blob(vec![6]),
                ]
            );
        }
    }

    #[test]
    pub fn test_db_stmt_bind_positional() {
        unsafe {
            let path = CString::new(":memory:").unwrap();
            let config = c::zefirdb_database_config_t {
                path: path.as_ptr(),
                ..Default::default()
            };
            let mut db = std::ptr::null();
            let status = zefirdb_database_new(&config, &mut db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let status = zefirdb_database_open(db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let mut connection = std::ptr::null_mut();
            let status = zefirdb_database_connect(db, &mut connection, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let sql = c"SELECT ?, ?, ?, ?, ?";
            let mut statement = std::ptr::null_mut();
            let status = zefirdb_connection_prepare_single(
                connection,
                sql.as_ptr(),
                &mut statement,
                std::ptr::null_mut(),
            );
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            assert_eq!(
                zefirdb_statement_bind_positional_null(statement, 1),
                zefirdb_status_code_t::ZEFIRDB_OK
            );
            assert_eq!(
                zefirdb_statement_bind_positional_int(statement, 2, 2),
                zefirdb_status_code_t::ZEFIRDB_OK
            );
            assert_eq!(
                zefirdb_statement_bind_positional_double(statement, 3, 2.71),
                zefirdb_status_code_t::ZEFIRDB_OK
            );
            let text = "5";
            assert_eq!(
                zefirdb_statement_bind_positional_text(
                    statement,
                    4,
                    text.as_ptr() as *const std::ffi::c_char,
                    text.len()
                ),
                zefirdb_status_code_t::ZEFIRDB_OK
            );
            let blob = [6];
            assert_eq!(
                zefirdb_statement_bind_positional_blob(statement, 5, blob.as_ptr(), blob.len()),
                zefirdb_status_code_t::ZEFIRDB_OK
            );

            let columns = zefirdb_statement_column_count(statement);
            assert_eq!(columns, 5);
            let mut collected = Vec::new();
            loop {
                let status = zefirdb_statement_step(statement, std::ptr::null_mut());
                if status == zefirdb_status_code_t::ZEFIRDB_IO {
                    let status = zefirdb_statement_run_io(statement, std::ptr::null_mut());
                    assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);
                    continue;
                }
                if status == zefirdb_status_code_t::ZEFIRDB_DONE {
                    break;
                }
                if status == zefirdb_status_code_t::ZEFIRDB_ROW {
                    for i in 0..columns {
                        collected.push(value_from_c_value(statement, i as usize));
                    }
                    continue;
                }
                panic!("unexpected");
            }

            zefirdb_statement_deinit(statement);
            zefirdb_connection_deinit(connection);
            zefirdb_database_deinit(db);

            assert_eq!(
                collected,
                vec![
                    zefirdb_core::Value::Null,
                    zefirdb_core::Value::from_i64(2),
                    zefirdb_core::Value::from_f64(2.71),
                    zefirdb_core::Value::Text(Text::new("5")),
                    zefirdb_core::Value::Blob(vec![6]),
                ]
            );
        }
    }

    #[test]
    pub fn test_db_stmt_bind_named() {
        unsafe {
            let path = CString::new(":memory:").unwrap();
            let config = c::zefirdb_database_config_t {
                path: path.as_ptr(),
                ..Default::default()
            };
            let mut db = std::ptr::null();
            let status = zefirdb_database_new(&config, &mut db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let status = zefirdb_database_open(db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let mut connection = std::ptr::null_mut();
            let status = zefirdb_database_connect(db, &mut connection, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let sql = c"SELECT :e, :d, :c, :b, :a";
            let mut statement = std::ptr::null_mut();
            let status = zefirdb_connection_prepare_single(
                connection,
                sql.as_ptr(),
                &mut statement,
                std::ptr::null_mut(),
            );
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            assert_eq!(
                zefirdb_statement_bind_positional_null(
                    statement,
                    zefirdb_statement_named_position(statement, c":e".as_ptr()) as usize
                ),
                zefirdb_status_code_t::ZEFIRDB_OK
            );
            assert_eq!(
                zefirdb_statement_bind_positional_int(
                    statement,
                    zefirdb_statement_named_position(statement, c":d".as_ptr()) as usize,
                    2
                ),
                zefirdb_status_code_t::ZEFIRDB_OK
            );
            assert_eq!(
                zefirdb_statement_bind_positional_double(
                    statement,
                    zefirdb_statement_named_position(statement, c":c".as_ptr()) as usize,
                    2.71
                ),
                zefirdb_status_code_t::ZEFIRDB_OK
            );
            let text = "5";
            assert_eq!(
                zefirdb_statement_bind_positional_text(
                    statement,
                    zefirdb_statement_named_position(statement, c":b".as_ptr()) as usize,
                    text.as_ptr() as *const std::ffi::c_char,
                    text.len()
                ),
                zefirdb_status_code_t::ZEFIRDB_OK
            );
            let blob = [6];
            assert_eq!(
                zefirdb_statement_bind_positional_blob(
                    statement,
                    zefirdb_statement_named_position(statement, c":a".as_ptr()) as usize,
                    blob.as_ptr(),
                    blob.len()
                ),
                zefirdb_status_code_t::ZEFIRDB_OK
            );

            let columns = zefirdb_statement_column_count(statement);
            assert_eq!(columns, 5);
            let mut collected = Vec::new();
            loop {
                let status = zefirdb_statement_step(statement, std::ptr::null_mut());
                if status == zefirdb_status_code_t::ZEFIRDB_IO {
                    let status = zefirdb_statement_run_io(statement, std::ptr::null_mut());
                    assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);
                    continue;
                }
                if status == zefirdb_status_code_t::ZEFIRDB_DONE {
                    break;
                }
                if status == zefirdb_status_code_t::ZEFIRDB_ROW {
                    for i in 0..columns {
                        collected.push(value_from_c_value(statement, i as usize));
                    }
                    continue;
                }
                panic!("unexpected");
            }

            zefirdb_statement_deinit(statement);
            zefirdb_connection_deinit(connection);
            zefirdb_database_deinit(db);

            assert_eq!(
                collected,
                vec![
                    zefirdb_core::Value::Null,
                    zefirdb_core::Value::from_i64(2),
                    zefirdb_core::Value::from_f64(2.71),
                    zefirdb_core::Value::Text(Text::new("5")),
                    zefirdb_core::Value::Blob(vec![6]),
                ]
            );
        }
    }

    #[test]
    pub fn test_db_stmt_named_position_requires_prefixed_name() {
        unsafe {
            let path = CString::new(":memory:").unwrap();
            let config = c::zefirdb_database_config_t {
                path: path.as_ptr(),
                ..Default::default()
            };
            let mut db = std::ptr::null();
            let status = zefirdb_database_new(&config, &mut db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let status = zefirdb_database_open(db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let mut connection = std::ptr::null_mut();
            let status = zefirdb_database_connect(db, &mut connection, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let sql = c"SELECT :e";
            let mut statement = std::ptr::null_mut();
            let status = zefirdb_connection_prepare_single(
                connection,
                sql.as_ptr(),
                &mut statement,
                std::ptr::null_mut(),
            );
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            assert_eq!(
                zefirdb_statement_named_position(statement, c":e".as_ptr()),
                1
            );
            assert_eq!(
                zefirdb_statement_named_position(statement, c"e".as_ptr()),
                -1
            );

            zefirdb_statement_deinit(statement);
            zefirdb_connection_deinit(connection);
            zefirdb_database_deinit(db);
        }
    }

    #[test]
    pub fn test_db_stmt_bind_positional_out_of_bounds() {
        unsafe {
            let path = CString::new(":memory:").unwrap();
            let config = c::zefirdb_database_config_t {
                path: path.as_ptr(),
                ..Default::default()
            };
            let mut db = std::ptr::null();
            let status = zefirdb_database_new(&config, &mut db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let status = zefirdb_database_open(db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let mut connection = std::ptr::null_mut();
            let status = zefirdb_database_connect(db, &mut connection, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let sql = c"SELECT ?1";
            let mut statement = std::ptr::null_mut();
            let status = zefirdb_connection_prepare_single(
                connection,
                sql.as_ptr(),
                &mut statement,
                std::ptr::null_mut(),
            );
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            assert_eq!(
                zefirdb_statement_bind_positional_int(statement, 1, 1),
                zefirdb_status_code_t::ZEFIRDB_OK
            );
            assert_eq!(
                zefirdb_statement_bind_positional_int(statement, 2, 2),
                zefirdb_status_code_t::ZEFIRDB_MISUSE
            );

            zefirdb_statement_deinit(statement);
            zefirdb_connection_deinit(connection);
            zefirdb_database_deinit(db);
        }
    }

    #[test]
    pub fn test_db_stmt_sparse_positional_slot_range_matches_sqlite() {
        unsafe {
            let path = CString::new(":memory:").unwrap();
            let config = c::zefirdb_database_config_t {
                path: path.as_ptr(),
                ..Default::default()
            };
            let mut db = std::ptr::null();
            let status = zefirdb_database_new(&config, &mut db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let status = zefirdb_database_open(db, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let mut connection = std::ptr::null_mut();
            let status = zefirdb_database_connect(db, &mut connection, std::ptr::null_mut());
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            let sql = c"SELECT ?3";
            let mut statement = std::ptr::null_mut();
            let status = zefirdb_connection_prepare_single(
                connection,
                sql.as_ptr(),
                &mut statement,
                std::ptr::null_mut(),
            );
            assert_eq!(status, zefirdb_status_code_t::ZEFIRDB_OK);

            assert_eq!(zefirdb_statement_parameters_count(statement), 3);
            assert_eq!(
                zefirdb_statement_bind_positional_int(statement, 1, 1),
                zefirdb_status_code_t::ZEFIRDB_OK
            );
            assert_eq!(
                zefirdb_statement_bind_positional_int(statement, 3, 3),
                zefirdb_status_code_t::ZEFIRDB_OK
            );
            assert_eq!(
                zefirdb_statement_bind_positional_int(statement, 4, 4),
                zefirdb_status_code_t::ZEFIRDB_MISUSE
            );

            zefirdb_statement_deinit(statement);
            zefirdb_connection_deinit(connection);
            zefirdb_database_deinit(db);
        }
    }
}
