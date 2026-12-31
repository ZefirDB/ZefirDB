use std::{
    collections::HashMap,
    ffi::{CStr, CString},
    fmt::Display,
    ops::Deref,
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc, Mutex, Once, RwLock, Weak,
    },
    task::Waker,
    time::Duration,
};
use tracing::level_filters::LevelFilter;
use tracing_subscriber::{
    fmt::{self, format::Writer},
    layer::{Context, SubscriberExt},
    util::SubscriberInitExt,
    EnvFilter, Layer,
};
use zefirdb_core::{
    storage::database::DatabaseFile, types::AsValueRef, ConnectOpts, Connection, Database,
    DatabaseOpts, DatabaseStorage, EncryptionKey, IOResult, OpenDbAsyncState, OpenFlags,
    OpenOptions, PageCodec, PageCodecContext, PageCodecHeaderInfo, PageCodecId, PageLocation,
    QueryMode, Statement, StepResult, ZefirError, IO,
};
use zefirdb_sqlite::SqliteDialect;

use crate::{
    assert_send, assert_sync,
    capi::{self, c},
    ConcurrentGuard, IoBackend,
};

assert_send!(ZefirDatabase, ZefirConnection, ZefirStatement);
assert_sync!(ZefirDatabase);

#[derive(Default)]
pub struct SyncBusyGate {
    active: AtomicBool,
}

impl SyncBusyGate {
    pub fn set_active(&self, active: bool) {
        self.active.store(active, Ordering::Release);
    }

    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::Acquire)
    }
}

pub struct SyncBusyGuard {
    gate: Arc<SyncBusyGate>,
}

impl SyncBusyGuard {
    pub fn new(gate: Arc<SyncBusyGate>) -> Self {
        gate.set_active(true);
        Self { gate }
    }
}

impl Drop for SyncBusyGuard {
    fn drop(&mut self) {
        self.gate.set_active(false);
    }
}

pub use zefirdb_core::types::FromValue;
use zefirdb_core::SessionRole;
pub use zefirdb_ext::{
    AggCtx, ContextDestructor, FinalizeFunction, InitAggFunction, ResultCode, ScalarFunction,
    StepFunction, Value as ExtensionValue, ValueDestructor,
};
pub type EncryptionOpts = zefirdb_core::EncryptionOpts;
pub type Value = zefirdb_core::Value;
pub type ValueRef<'a> = zefirdb_core::types::ValueRef<'a>;
pub type Text = zefirdb_core::types::Text;
pub type TextRef<'a> = zefirdb_core::types::TextRef<'a>;
pub type Numeric = zefirdb_core::Numeric;
pub type Double = zefirdb_core::Double;

pub struct ZefirLog<'a> {
    pub message: &'a str,
    pub target: &'a str,
    pub file: &'a str,
    pub timestamp: u64,
    pub line: usize,
    pub level: &'a str,
}

type Logger = dyn Fn(ZefirLog<'_>) + Send + Sync + 'static;
pub struct ZefirSetupConfig {
    pub logger: Option<Box<Logger>>,
    pub log_level: Option<String>,
}

fn logger_wrap(log: ZefirLog<'_>, logger: unsafe extern "C" fn(*const c::zefirdb_log_t)) {
    let Ok(message_cstr) = std::ffi::CString::new(log.message) else {
        return;
    };
    let Ok(target_cstr) = std::ffi::CString::new(log.target) else {
        return;
    };
    let Ok(file_cstr) = std::ffi::CString::new(log.file) else {
        return;
    };
    unsafe {
        logger(&c::zefirdb_log_t {
            message: message_cstr.as_ptr(),
            target: target_cstr.as_ptr(),
            file: file_cstr.as_ptr(),
            timestamp: log.timestamp,
            line: log.line,
            level: match log.level {
                "TRACE" => capi::c::zefirdb_tracing_level_t::ZEFIRDB_TRACING_LEVEL_TRACE,
                "DEBUG" => capi::c::zefirdb_tracing_level_t::ZEFIRDB_TRACING_LEVEL_DEBUG,
                "INFO" => capi::c::zefirdb_tracing_level_t::ZEFIRDB_TRACING_LEVEL_INFO,
                "WARN" => capi::c::zefirdb_tracing_level_t::ZEFIRDB_TRACING_LEVEL_WARN,
                _ => capi::c::zefirdb_tracing_level_t::ZEFIRDB_TRACING_LEVEL_ERROR,
            },
        })
    };
}

impl ZefirSetupConfig {
    /// helper method to restore [ZefirSetupConfig] instance from C representation
    /// this method is used in the capi wrappers
    ///
    /// # Safety
    /// [c::zefirdb_config_t::log_level] field must be valid C-string pointer or null
    pub unsafe fn from_capi(config: *const c::zefirdb_config_t) -> Result<Self, ZefirDBError> {
        if config.is_null() {
            return Err(ZefirDBError::Misuse(
                "config pointer must be not null".to_string(),
            ));
        }
        let config = *config;
        Ok(Self {
            log_level: if !config.log_level.is_null() {
                Some(str_from_c_str(config.log_level)?.to_string())
            } else {
                None
            },
            logger: if let Some(logger) = config.logger {
                Some(Box::new(move |log| logger_wrap(log, logger)))
            } else {
                None
            },
        })
    }
}

#[derive(Clone)]
pub struct ZefirDatabaseConfig {
    /// path to the database file or ":memory:" for in-memory connection
    pub path: String,

    /// comma-separated list of experimental features to enable
    /// this field is intentionally just a string in order to make enablement of experimental features as flexible as possible
    pub experimental_features: Option<String>,

    /// if true, library methods will return Io status code and delegate Io loop to the caller
    /// if false, library will spin IO itself in case of Io status code and never return it to the caller
    pub async_io: bool,

    /// optional encryption parameters for local data encryption
    /// as encryption is experimental - [Self::experimental_features] must have "encryption" in the list
    pub encryption: Option<EncryptionOpts>,

    /// optional VFS parameter explicitly specifying FS backend for the database.
    /// Available options are:
    /// - "memory": in-memory backend
    /// - "syscall": generic syscall backend
    /// - "io_uring": IO uring (supported only on Linux)
    pub vfs: IoBackend,

    /// optional custom IO provided by the caller
    pub io: Option<Arc<dyn IO>>,

    /// optional custom DatabaseStorage provided by the caller
    /// if provided, caller must guarantee that IO used by the ZefirDatabase will be consistent with underlying DatabaseStorage IO
    pub db_file: Option<Arc<dyn DatabaseStorage>>,

    /// optional external page codec provided by the caller
    pub page_codec: Option<Arc<dyn PageCodec>>,

    /// database open flags
    pub open_flags: OpenFlags,
}

#[derive(Clone)]
struct CApiPageCodec {
    inner: Arc<CApiPageCodecInner>,
}

struct CApiPageCodecInner {
    raw: c::zefirdb_page_codec_v1_t,
}

// SAFETY: external page codecs are an FFI contract. Callers that install a codec must keep the
// context and callbacks valid and thread-safe for the database lifetime.
unsafe impl Send for CApiPageCodecInner {}
// SAFETY: see the Send impl; ZefirDB may read/write pages through shared database state.
unsafe impl Sync for CApiPageCodecInner {}

impl std::fmt::Debug for CApiPageCodec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CApiPageCodec")
            .field("abi_version", &self.inner.raw.abi_version)
            .field("ctx", &"<opaque>")
            .finish()
    }
}

impl Drop for CApiPageCodecInner {
    fn drop(&mut self) {
        if let Some(destroy) = self.raw.destroy {
            unsafe { destroy(self.raw.ctx) };
        }
    }
}

impl CApiPageCodec {
    unsafe fn from_capi(codec: *const c::zefirdb_page_codec_v1_t) -> Result<Self, ZefirDBError> {
        if codec.is_null() {
            return Err(ZefirDBError::Misuse(
                "page codec pointer must be not null".to_string(),
            ));
        }
        let raw = unsafe {
            c::zefirdb_page_codec_v1_t {
                abi_version: (*codec).abi_version,
                ctx: (*codec).ctx,
                reserved_space: (*codec).reserved_space,
                codec_id: (*codec).codec_id,
                destroy: (*codec).destroy,
                probe_header: (*codec).probe_header,
                decode_page: (*codec).decode_page,
                encode_page: (*codec).encode_page,
            }
        };
        if raw.abi_version != 1 {
            return Err(ZefirDBError::Misuse(format!(
                "unsupported page codec ABI version {}",
                raw.abi_version
            )));
        }
        if raw.decode_page.is_none() || raw.encode_page.is_none() {
            return Err(ZefirDBError::Misuse(
                "page codec decode_page and encode_page callbacks are required".to_string(),
            ));
        }
        if raw.codec_id == [0; 16] {
            return Err(ZefirDBError::Misuse(
                "page codec codec_id must be a stable non-zero identifier".to_string(),
            ));
        }
        Ok(Self {
            inner: Arc::new(CApiPageCodecInner { raw }),
        })
    }

    fn callback_error(error: *const std::ffi::c_char, operation: &str) -> ZefirError {
        if error.is_null() {
            return ZefirError::InvalidArgument(format!("page codec {operation} failed"));
        }
        let message = unsafe { CStr::from_ptr(error) }.to_string_lossy();
        ZefirError::InvalidArgument(format!("page codec {operation} failed: {message}"))
    }

    fn location_to_c(location: PageLocation) -> c::zefirdb_codec_location_t {
        match location {
            PageLocation::Database => c::zefirdb_codec_location_t_ZEFIRDB_CODEC_LOCATION_DATABASE,
            PageLocation::Wal => c::zefirdb_codec_location_t_ZEFIRDB_CODEC_LOCATION_WAL,
        }
    }

    fn transform(
        &self,
        operation: &str,
        callback: c::zefirdb_page_codec_transform_t,
        context: PageCodecContext,
        page: &[u8],
        output: &mut [u8],
    ) -> Result<(), ZefirError> {
        let Some(callback) = callback else {
            return Err(ZefirError::InvalidArgument(format!(
                "page codec {operation} callback is not configured"
            )));
        };
        let mut error = std::ptr::null();
        let status = unsafe {
            callback(
                self.inner.raw.ctx,
                context.page_no,
                Self::location_to_c(context.location),
                page.as_ptr(),
                page.len(),
                output.as_mut_ptr(),
                output.len(),
                &mut error,
            )
        };
        if status != 0 {
            return Err(Self::callback_error(error, operation));
        }
        Ok(())
    }
}

impl PageCodec for CApiPageCodec {
    fn codec_id(&self) -> PageCodecId {
        PageCodecId::new(self.inner.raw.codec_id)
    }

    fn bootstrap_page_info(
        &self,
        raw_page1_prefix: &[u8],
    ) -> Result<PageCodecHeaderInfo, ZefirError> {
        let Some(probe_header) = self.inner.raw.probe_header else {
            return PageCodecHeaderInfo::from_visible_sqlite_header(raw_page1_prefix);
        };
        let mut out = c::zefirdb_page_codec_header_info_t::default();
        let mut error = std::ptr::null();
        let status = unsafe {
            probe_header(
                self.inner.raw.ctx,
                raw_page1_prefix.as_ptr(),
                raw_page1_prefix.len(),
                &mut out,
                &mut error,
            )
        };
        if status != 0 {
            return Err(Self::callback_error(error, "probe_header"));
        }
        if out.is_supported == 0 {
            return Err(ZefirError::NotADB);
        }
        Ok(PageCodecHeaderInfo {
            page_size: out.page_size as usize,
            reserved_space: out.reserved_space,
        })
    }

    fn required_reserved_bytes(&self) -> u8 {
        self.inner.raw.reserved_space
    }

    fn encode_page(
        &self,
        context: PageCodecContext,
        page: &[u8],
        output: &mut [u8],
    ) -> Result<(), ZefirError> {
        self.transform(
            "encode_page",
            self.inner.raw.encode_page,
            context,
            page,
            output,
        )
    }

    fn decode_page(
        &self,
        context: PageCodecContext,
        page: &[u8],
        output: &mut [u8],
    ) -> Result<(), ZefirError> {
        self.transform(
            "decode_page",
            self.inner.raw.decode_page,
            context,
            page,
            output,
        )
    }
}

impl ZefirDatabaseConfig {
    /// Build the typed [`zefirdb_core::DatabaseOpts`] from the comma-separated
    /// [`Self::experimental_features`] string. The feature-name tokens are the
    /// SDK/CLI-facing names; unknown names are ignored and `"strict"` is a
    /// no-op (strict tables are always enabled). This keeps the
    /// string -> typed-options translation in the SDK layer where the string
    /// representation lives, instead of in `zefirdb_core`.
    pub fn database_opts(&self) -> DatabaseOpts {
        let mut opts = DatabaseOpts::new();
        let Some(experimental_features) = &self.experimental_features else {
            return opts;
        };
        for feature in experimental_features.split(',').map(|s| s.trim()) {
            opts = match feature {
                "views" => opts.with_views(true),
                "index_method" => opts.with_index_method(true),
                "custom_types" => opts.with_custom_types(true),
                "autovacuum" => opts.with_autovacuum(true),
                "vacuum" => opts.with_vacuum(true),
                "encryption" | "sync_encryption" => opts.with_encryption(true),
                "attach" => opts.with_attach(true),
                "multiprocess_wal" => opts.with_multiprocess_wal(true),
                "without_rowid" => opts.with_without_rowid(true),
                "mvcc_passive_checkpoint" => opts.with_experimental_mvcc_passive_checkpoint(true),
                // "strict" and "generated_columns" are always enabled, kept for backwards compatibility
                _ => opts,
            };
        }
        opts
    }
}

pub fn zefirdb_slice_from_bytes(bytes: &[u8]) -> capi::c::zefirdb_slice_ref_t {
    capi::c::zefirdb_slice_ref_t {
        ptr: bytes.as_ptr() as *const std::ffi::c_void,
        len: bytes.len(),
    }
}

pub fn zefirdb_slice_null() -> capi::c::zefirdb_slice_ref_t {
    capi::c::zefirdb_slice_ref_t {
        ptr: std::ptr::null(),
        len: 0,
    }
}

/// # Safety
/// ptr must be valid C-string pointer or null
pub unsafe fn str_from_c_str<'a>(ptr: *const std::ffi::c_char) -> Result<&'a str, ZefirDBError> {
    if ptr.is_null() {
        return Err(ZefirDBError::Misuse(
            "expected zero terminated c string, got null pointer".to_string(),
        ));
    }
    let c_str = std::ffi::CStr::from_ptr(ptr);
    match c_str.to_str() {
        Ok(s) => Ok(s),
        Err(err) => Err(ZefirDBError::Misuse(format!(
            "expected zero terminated c-string representing utf-8 value: {err}"
        ))),
    }
}

/// # Safety
/// memory range [ptr..ptr + len) must be valid
pub unsafe fn str_from_slice<'a>(
    ptr: *const std::ffi::c_char,
    len: usize,
) -> Result<&'a str, ZefirDBError> {
    let slice = bytes_from_slice(ptr, len)?;
    match std::str::from_utf8(slice) {
        Ok(s) => Ok(s),
        Err(err) => Err(ZefirDBError::Misuse(format!(
            "expected string slice representing utf-8 value: {err}"
        ))),
    }
}

/// # Safety
/// memory range [ptr..ptr + len) must be valid
pub unsafe fn bytes_from_slice<'a>(
    ptr: *const std::ffi::c_char,
    len: usize,
) -> Result<&'a [u8], ZefirDBError> {
    if len == 0 {
        return Ok(&[]);
    }
    if ptr.is_null() {
        return Err(ZefirDBError::Misuse(
            "expected slice, got null pointer".to_string(),
        ));
    }
    Ok(std::slice::from_raw_parts(ptr.cast::<u8>(), len))
}

/// SAFETY: slice must points to the valid memory
pub fn bytes_from_zefirdb_slice<'a>(
    slice: capi::c::zefirdb_slice_ref_t,
) -> Result<&'a [u8], ZefirDBError> {
    if slice.ptr.is_null() {
        return Err(ZefirDBError::Misuse(
            "expected slice representing utf-8 value, got null".to_string(),
        ));
    }
    Ok(unsafe { std::slice::from_raw_parts(slice.ptr as *const u8, slice.len) })
}

/// SAFETY: slice must points to the valid memory
pub fn str_from_zefirdb_slice<'a>(
    slice: capi::c::zefirdb_slice_ref_t,
) -> Result<&'a str, ZefirDBError> {
    if slice.ptr.is_null() {
        return Err(ZefirDBError::Misuse(
            "expected slice representing utf-8 value, got null".to_string(),
        ));
    }
    let s = unsafe { std::slice::from_raw_parts(slice.ptr as *const u8, slice.len) };
    match std::str::from_utf8(s) {
        Ok(s) => Ok(s),
        Err(err) => Err(ZefirDBError::Misuse(format!(
            "expected slice representing utf-8 value: {err}"
        ))),
    }
}

impl ZefirDatabaseConfig {
    /// helper method to restore [ZefirSetupConfig] instance from C representation
    /// this method is used in the capi wrappers
    ///
    /// # Safety
    /// [c::zefirdb_database_config_t::path] field must be valid C-string pointer
    /// [c::zefirdb_database_config_t::experimental_features] field must be valid C-string pointer or null
    pub unsafe fn from_capi(
        config: *const c::zefirdb_database_config_t,
    ) -> Result<Self, ZefirDBError> {
        if config.is_null() {
            return Err(ZefirDBError::Misuse(
                "config pointer must be not null".to_string(),
            ));
        }
        let config = *config;
        let encryption_cipher = if !config.encryption_cipher.is_null() {
            Some(str_from_c_str(config.encryption_cipher)?.to_string())
        } else {
            None
        };
        let encryption_hexkey = if !config.encryption_hexkey.is_null() {
            Some(str_from_c_str(config.encryption_hexkey)?.to_string())
        } else {
            None
        };
        if encryption_cipher.is_some() != encryption_hexkey.is_some() {
            return Err(ZefirDBError::Misuse(
                "either both encryption cipher and key must be set or no".to_string(),
            ));
        }
        if encryption_cipher.is_some() && !config.page_codec.is_null() {
            return Err(ZefirDBError::Misuse(
                "built-in encryption cannot be combined with an external page codec".to_string(),
            ));
        }
        let open_flags = open_flags_from_capi(config.open_flags)?;
        Ok(Self {
            path: str_from_c_str(config.path)?.to_string(),
            experimental_features: if !config.experimental_features.is_null() {
                Some(str_from_c_str(config.experimental_features)?.to_string())
            } else {
                None
            },
            async_io: config.async_io != 0,
            encryption: encryption_cipher.map(|encryption_cipher| EncryptionOpts {
                cipher: encryption_cipher,
                hexkey: encryption_hexkey.unwrap(),
            }),
            vfs: if !config.vfs.is_null() {
                str_from_c_str(config.vfs)?.into()
            } else {
                IoBackend::Default
            },
            io: None,
            db_file: None,
            page_codec: if !config.page_codec.is_null() {
                Some(Arc::new(CApiPageCodec::from_capi(config.page_codec)?))
            } else {
                None
            },
            open_flags,
        })
    }
}

fn open_flags_from_capi(flags: u32) -> Result<OpenFlags, ZefirDBError> {
    const READONLY: u32 = c::zefirdb_database_open_flags_t_ZEFIRDB_DATABASE_OPEN_READONLY;
    if flags & !READONLY != 0 {
        return Err(ZefirDBError::Misuse(format!(
            "unknown database open flags: 0x{flags:x}"
        )));
    }

    if flags & READONLY != 0 {
        Ok(OpenFlags::ReadOnly)
    } else {
        Ok(OpenFlags::default())
    }
}

pub struct ZefirDatabase {
    config: ZefirDatabaseConfig,
    open_state: Mutex<ZefirDatabaseOpenState>,
    db: Arc<Mutex<Option<Arc<Database>>>>,
    io: Mutex<Option<Arc<dyn zefirdb_core::IO>>>,
}

/// Phase tracking for async ZefirDatabase opening
#[derive(Default, Clone, Copy)]
pub enum ZefirDatabaseOpenPhase {
    #[default]
    Init,
    Opening,
    Done,
}

/// State machine for async ZefirDatabase opening
pub struct ZefirDatabaseOpenState {
    phase: ZefirDatabaseOpenPhase,
    io: Option<Arc<dyn IO>>,
    db_file: Option<Arc<dyn DatabaseStorage>>,
    opts: Option<DatabaseOpts>,
    open_flags: OpenFlags,
    /// The state of [Database::open_async]. It is large, and the database keeps
    /// this struct for as long as it is open, so the state is boxed when the
    /// open starts and dropped when the open is done.
    open_db_state: Option<Box<OpenDbAsyncState>>,
}

impl Default for ZefirDatabaseOpenState {
    fn default() -> Self {
        Self::new()
    }
}

impl ZefirDatabaseOpenState {
    pub fn new() -> Self {
        Self {
            phase: ZefirDatabaseOpenPhase::Init,
            io: None,
            db_file: None,
            opts: None,
            open_flags: OpenFlags::default(),
            open_db_state: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum ZefirStatusCode {
    Done,
    Row,
    Io,
}

#[derive(Debug, Clone)]
pub enum ZefirDBError {
    Busy(String),
    BusySnapshot(String),
    Interrupt(String),
    Error(String),
    Misuse(String),
    Constraint(String),
    Readonly(String),
    DatabaseFull(String),
    NotAdb(String),
    Corrupt(String),
    IoError(std::io::ErrorKind, &'static str),
    /// A value has the wrong type for the operation, as SQLITE_MISMATCH reports.
    /// For example, an INTEGER PRIMARY KEY column set to a value that is not an integer.
    Mismatch(String),
}

impl ZefirStatusCode {
    pub fn to_capi(self) -> capi::c::zefirdb_status_code_t {
        match self {
            ZefirStatusCode::Done => capi::c::zefirdb_status_code_t::ZEFIRDB_DONE,
            ZefirStatusCode::Row => capi::c::zefirdb_status_code_t::ZEFIRDB_ROW,
            ZefirStatusCode::Io => capi::c::zefirdb_status_code_t::ZEFIRDB_IO,
        }
    }
}

fn result_code_to_result(result: ResultCode, operation: &str) -> Result<(), ZefirDBError> {
    if result.is_ok() {
        Ok(())
    } else {
        Err(ZefirDBError::Error(format!("{operation} failed: {result}")))
    }
}

impl ZefirDBError {
    /// # Safety
    /// error_opt_out must be a valid pointer or null
    pub unsafe fn to_capi(
        &self,
        error_opt_out: *mut *const std::ffi::c_char,
    ) -> capi::c::zefirdb_status_code_t {
        if !error_opt_out.is_null() {
            let message = str_to_c_string(&self.to_string());
            unsafe { *error_opt_out = message };
        }
        self.to_capi_code()
    }
    pub fn to_capi_code(&self) -> capi::c::zefirdb_status_code_t {
        match self {
            ZefirDBError::Busy(_) => capi::c::zefirdb_status_code_t::ZEFIRDB_BUSY,
            ZefirDBError::BusySnapshot(_) => capi::c::zefirdb_status_code_t::ZEFIRDB_BUSY_SNAPSHOT,
            ZefirDBError::Interrupt(_) => capi::c::zefirdb_status_code_t::ZEFIRDB_INTERRUPT,
            ZefirDBError::Error(_) => capi::c::zefirdb_status_code_t::ZEFIRDB_ERROR,
            ZefirDBError::Misuse(_) => capi::c::zefirdb_status_code_t::ZEFIRDB_MISUSE,
            ZefirDBError::Constraint(_) => capi::c::zefirdb_status_code_t::ZEFIRDB_CONSTRAINT,
            ZefirDBError::Readonly(_) => capi::c::zefirdb_status_code_t::ZEFIRDB_READONLY,
            ZefirDBError::DatabaseFull(_) => capi::c::zefirdb_status_code_t::ZEFIRDB_DATABASE_FULL,
            ZefirDBError::NotAdb(_) => capi::c::zefirdb_status_code_t::ZEFIRDB_NOTADB,
            ZefirDBError::Corrupt(_) => capi::c::zefirdb_status_code_t::ZEFIRDB_CORRUPT,
            ZefirDBError::IoError(..) => capi::c::zefirdb_status_code_t::ZEFIRDB_IOERR,
            ZefirDBError::Mismatch(_) => capi::c::zefirdb_status_code_t::ZEFIRDB_MISMATCH,
        }
    }
}

impl Display for ZefirDBError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ZefirDBError::Busy(s)
            | ZefirDBError::BusySnapshot(s)
            | ZefirDBError::Interrupt(s)
            | ZefirDBError::Error(s)
            | ZefirDBError::Misuse(s)
            | ZefirDBError::Constraint(s)
            | ZefirDBError::Readonly(s)
            | ZefirDBError::DatabaseFull(s)
            | ZefirDBError::NotAdb(s)
            | ZefirDBError::Corrupt(s)
            | ZefirDBError::Mismatch(s) => f.write_str(s),
            ZefirDBError::IoError(kind, op) => write!(f, "I/O error ({op}): {kind}"),
        }
    }
}

pub fn str_to_c_string(message: &str) -> *const std::ffi::c_char {
    let Ok(message) = std::ffi::CString::new(message) else {
        return std::ptr::null();
    };
    message.into_raw()
}

pub fn c_string_to_str(ptr: *const std::ffi::c_char) -> std::ffi::CString {
    unsafe { std::ffi::CString::from_raw(ptr as *mut std::ffi::c_char) }
}

impl From<Box<ZefirError>> for ZefirDBError {
    fn from(value: Box<ZefirError>) -> Self {
        (*value).into()
    }
}

impl From<ZefirError> for ZefirDBError {
    fn from(value: ZefirError) -> Self {
        match value {
            ZefirError::ForeignKeyConstraint(e) | ZefirError::Constraint(e) => {
                ZefirDBError::Constraint(e)
            }
            // A Raise is a RAISE(ABORT | FAIL | ROLLBACK) error, and SQLite
            // reports it as SQLITE_CONSTRAINT.
            ZefirError::Raise(_, e) => ZefirDBError::Constraint(e.to_string()),
            ZefirError::ConstraintViolation(violation) => {
                ZefirDBError::Constraint(violation.message)
            }
            e if e.is_constraint_failure() => ZefirDBError::Constraint(e.to_string()),
            ZefirError::Corrupt(e) => ZefirDBError::Corrupt(e),
            e @ ZefirError::DatatypeMismatch => ZefirDBError::Mismatch(e.to_string()),
            ZefirError::NotADB => ZefirDBError::NotAdb("file is not a database".to_string()),
            e @ (ZefirError::DatabaseFull | ZefirError::SequenceExhausted(_)) => {
                ZefirDBError::DatabaseFull(e.to_string())
            }
            ZefirError::ReadOnly => ZefirDBError::Readonly("database is readonly".to_string()),
            ZefirError::Busy => ZefirDBError::Busy("database is locked".to_string()),
            // Same-connection rejections carry SQLITE_BUSY semantics, but the
            // caller must finish/reset its own statement rather than wait.
            err @ ZefirError::StatementsInProgress(_) => ZefirDBError::Busy(err.to_string()),
            ZefirError::BusySnapshot => ZefirDBError::BusySnapshot(
                "database snapshot is stale, rollback and retry the transaction".to_string(),
            ),
            ZefirError::CommitDependencyAborted => ZefirDBError::BusySnapshot(
                "Commit dependency aborted, rollback and retry the whole transaction".to_string(),
            ),
            ZefirError::CompletionError(zefirdb_core::CompletionError::IOError(kind, op)) => {
                ZefirDBError::IoError(kind, op)
            }
            _ => ZefirDBError::Error(value.to_string()),
        }
    }
}

fn sync_busy_error() -> ZefirDBError {
    ZefirDBError::Busy("database is locked".to_string())
}

/// While a sync operation is active, statements fail with Busy, except on a connection that
/// holds the WAL write lock. The sync operation needs that lock to change the database, so it
/// cannot do so before that connection's COMMIT or ROLLBACK, and refusing them would only make
/// the sync operation wait longer.
fn sync_operation_active(sync_busy: Option<&Arc<SyncBusyGate>>, connection: &Connection) -> bool {
    sync_busy.is_some_and(|gate| gate.is_active()) && !connection.get_pager().holds_write_lock()
}

fn map_sync_transient_error(
    sync_busy: Option<&Arc<SyncBusyGate>>,
    error: ZefirError,
) -> ZefirDBError {
    match error {
        ZefirError::SchemaUpdated
        | ZefirError::CompletionError(zefirdb_core::CompletionError::ShortRead { .. })
            if sync_busy.is_some() =>
        {
            sync_busy_error()
        }
        other => ZefirDBError::from(other),
    }
}

static LOGGER: RwLock<Option<Box<Logger>>> = RwLock::new(None);
static SETUP: Once = Once::new();

struct CallbackLayer<F>
where
    F: Fn(ZefirLog<'_>) + Send + Sync + 'static,
{
    callback: F,
}

impl<S, F> tracing_subscriber::Layer<S> for CallbackLayer<F>
where
    S: tracing::Subscriber + for<'a> tracing_subscriber::registry::LookupSpan<'a>,
    F: Fn(ZefirLog<'_>) + Send + Sync + 'static,
{
    fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
        let mut buffer = String::new();
        let mut visitor = fmt::format::DefaultVisitor::new(Writer::new(&mut buffer), true);

        event.record(&mut visitor);

        let log = ZefirLog {
            level: event.metadata().level().as_str(),
            target: event.metadata().target(),
            message: &buffer,
            timestamp: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|t| t.as_secs())
                .unwrap_or(0),
            file: event.metadata().file().unwrap_or(""),
            line: event.metadata().line().unwrap_or(0) as usize,
        };

        (self.callback)(log);
    }
}

pub fn zefirdb_setup(config: ZefirSetupConfig) -> Result<(), ZefirDBError> {
    fn callback(log: ZefirLog<'_>) {
        let Ok(logger) = LOGGER.try_read() else {
            return;
        };

        if let Some(logger) = logger.as_ref() {
            logger(log)
        }
    }

    if let Some(logger) = config.logger {
        let mut guard = LOGGER.write().unwrap();
        *guard = Some(logger);
    }

    let level_filter = if let Some(log_level) = &config.log_level {
        match log_level.as_ref() {
            "error" => Some(LevelFilter::ERROR),
            "warn" => Some(LevelFilter::WARN),
            "info" => Some(LevelFilter::INFO),
            "debug" => Some(LevelFilter::DEBUG),
            "trace" => Some(LevelFilter::TRACE),
            _ => return Err(ZefirDBError::Error("unknown log level".to_string())),
        }
    } else {
        None
    };

    SETUP.call_once(|| {
        if let Some(level_filter) = level_filter {
            tracing_subscriber::registry()
                .with(CallbackLayer { callback }.with_filter(level_filter))
                .init();
        } else {
            tracing_subscriber::registry()
                .with(CallbackLayer { callback }.with_filter(EnvFilter::from_default_env()))
                .init();
        }
    });

    Ok(())
}

impl ZefirDatabase {
    /// return zefirdb version
    pub const fn version() -> &'static str {
        env!("CARGO_PKG_VERSION")
    }
    /// method to get [zefirdb_core::Database] instance which can be useful for code which integrates with sdk-kit
    pub fn db_core(&self) -> Result<Arc<zefirdb_core::Database>, ZefirDBError> {
        let db = self.db.lock().unwrap();
        match &*db {
            Some(db) => Ok(db.clone()),
            None => Err(ZefirDBError::Misuse("database must be opened".to_string())),
        }
    }

    /// method to get [zefirdb_core::IO] instance which can be useful for code which integrates with sdk-kit
    pub fn io(&self) -> Result<Arc<dyn zefirdb_core::IO>, ZefirDBError> {
        let io = self.io.lock().unwrap();
        match &*io {
            Some(io) => Ok(io.clone()),
            None => Err(ZefirDBError::Misuse("io must be opened".to_string())),
        }
    }

    /// create database holder struct but do not initialize it yet
    /// this can be useful for some environments, where IO operations must be executed in certain fashion (and open do IO under the hood)
    pub fn new(config: ZefirDatabaseConfig) -> Arc<Self> {
        Arc::new(Self {
            config,
            db: Arc::new(Mutex::new(None)),
            open_state: Mutex::new(ZefirDatabaseOpenState::new()),
            io: Mutex::new(None),
        })
    }

    /// Get the config IO or open a new vfs IO from the config
    fn open_vfs_io(&self) -> Result<Arc<dyn zefirdb_core::IO>, ZefirDBError> {
        let io: Arc<dyn zefirdb_core::IO + 'static> = if let Some(io) = &self.config.io {
            io.clone()
        } else {
            match self.config.vfs {
                IoBackend::Memory => Arc::new(zefirdb_core::MemoryIO::new()),
                IoBackend::Syscall => {
                    #[cfg(all(target_family = "unix", not(miri)))]
                    {
                        Arc::new(zefirdb_core::UnixIO::new().map_err(|e| {
                            ZefirDBError::Error(format!(
                                "unable to create generic syscall backend: {e}"
                            ))
                        })?)
                    }
                    #[cfg(any(not(target_family = "unix"), miri))]
                    {
                        Arc::new(zefirdb_core::PlatformIO::new().map_err(|e| {
                            ZefirDBError::Error(format!(
                                "unable to create generic syscall backend: {e}"
                            ))
                        })?)
                    }
                }
                #[cfg(all(target_os = "linux", not(miri)))]
                IoBackend::IoUring => Arc::new(
                    zefirdb_core::UringIO::new().map_err(|e| ZefirDBError::Error(e.to_string()))?,
                ),
                #[cfg(all(target_os = "windows", not(miri)))]
                IoBackend::IOCP => Arc::new(zefirdb_core::WindowsIOCP::new().map_err(|e| {
                    ZefirDBError::Error(format!("unable to create win_iocp backend: {e}"))
                })?),
                #[cfg(any(not(target_os = "linux"), miri))]
                IoBackend::IoUring => {
                    return Err(ZefirDBError::Error(
                        "io_uring is only available on Linux targets".to_string(),
                    ));
                }
                #[cfg(any(not(target_os = "windows"), miri))]
                IoBackend::IOCP => {
                    return Err(ZefirDBError::Error(
                        "win_iocp is only available on Windows targets".to_string(),
                    ));
                }
                IoBackend::Other(ref vfs) => {
                    Database::io_for_vfs(vfs).map_err(|e| ZefirDBError::Error(format!("{e}")))?
                }
                IoBackend::Default => match self.config.path.as_str() {
                    ":memory:" => Arc::new(zefirdb_core::MemoryIO::new()),
                    _ => Arc::new(zefirdb_core::PlatformIO::new()?),
                },
            }
        };
        Ok(io)
    }

    /// Async version of database opening that returns IOResult.
    /// Caller must drive the IO loop and pass state between calls.
    /// This is useful for environments where IO operations must be executed in a specific fashion.
    pub fn open(&self) -> Result<IOResult<()>, ZefirDBError> {
        loop {
            let mut state = self.open_state.lock().unwrap();
            match state.phase {
                ZefirDatabaseOpenPhase::Init => {
                    let inner_db = self.db.lock().unwrap();
                    if inner_db.is_some() {
                        return Err(ZefirDBError::Misuse(
                            "database must be opened only once".to_string(),
                        ));
                    }
                    // keep lock for the whole method since open_async must be called only once and never will be called concurrently

                    let io: Arc<dyn zefirdb_core::IO> = self.open_vfs_io()?;

                    // Store the IO so that it can be retrieved with `io()` call even if the database is still opening
                    *self.io.lock().unwrap() = Some(io.clone());

                    // Opts must be computed BEFORE the file open so we can apply
                    // OpenFlags::NoLock when multiprocess WAL is enabled — taking
                    // the OS-level fcntl lock here would block every other
                    // multiprocess process from opening the same file.
                    let opts = self.config.database_opts();

                    if self.config.encryption.is_some() && !opts.enable_encryption {
                        return Err(ZefirDBError::Error(
                            "encryption is experimental and must be explicitly enabled through experimental features list".to_string(),
                        ));
                    }
                    if self.config.encryption.is_some() && self.config.page_codec.is_some() {
                        return Err(ZefirDBError::Misuse(
                            "built-in encryption cannot be combined with an external page codec"
                                .to_string(),
                        ));
                    }
                    // Core checks the cipher and the key only in Database::open_async, after the
                    // file below is opened. Check them first, so that invalid options do not
                    // leave a new, empty database file.
                    if let Some(encryption) = &self.config.encryption {
                        encryption.validate()?;
                    }

                    let mut open_flags = self.config.open_flags;
                    if opts.enable_multiprocess_wal {
                        open_flags |= OpenFlags::NoLock;
                    }
                    let db_file = if let Some(db_file) = &self.config.db_file {
                        db_file.clone()
                    } else {
                        let file = io.open_file(&self.config.path, open_flags, true)?;
                        Arc::new(DatabaseFile::new(file))
                    };

                    state.io = Some(io);
                    state.db_file = Some(db_file);
                    state.opts = Some(opts);
                    state.open_flags = open_flags;
                    state.phase = ZefirDatabaseOpenPhase::Opening;
                }

                ZefirDatabaseOpenPhase::Opening => {
                    let io = state
                        .io
                        .as_ref()
                        .expect("io must be initialized in Init phase")
                        .clone();
                    let db_file = state
                        .db_file
                        .as_ref()
                        .expect("db_file must be initialized in Init phase")
                        .clone();
                    let opts = state.opts.expect("opts must be initialized in Init phase");
                    let open_flags = state.open_flags;

                    let options = OpenOptions::new(Arc::new(SqliteDialect))
                        .storage(db_file)
                        .flags(open_flags)
                        .db_opts(opts)
                        .encryption(self.config.encryption.clone())
                        .page_codec(self.config.page_codec.clone());
                    let open_db_state = state
                        .open_db_state
                        .get_or_insert_with(|| Box::new(OpenDbAsyncState::new()));
                    match Database::open_async(
                        open_db_state,
                        io.clone(),
                        &self.config.path,
                        &options,
                    )? {
                        IOResult::Done(db) => {
                            let mut inner_db = self.db.lock().unwrap();
                            *inner_db = Some(db);
                            state.open_db_state = None;
                            state.phase = ZefirDatabaseOpenPhase::Done;
                            return Ok(IOResult::Done(()));
                        }
                        IOResult::IO(io_completion) => {
                            if self.config.async_io {
                                return Ok(IOResult::IO(io_completion));
                            } else {
                                io_completion.wait(io.deref())?;
                            }
                        }
                    }
                }

                ZefirDatabaseOpenPhase::Done => {
                    return Ok(IOResult::Done(()));
                }
            }
        }
    }

    /// creates database connection
    /// database must be already opened with [Self::open] method
    pub fn connect(&self) -> Result<Arc<ZefirConnection>, ZefirDBError> {
        let inner_db = self.db.lock().unwrap();
        let Some(db) = inner_db.as_ref() else {
            return Err(ZefirDBError::Misuse(
                "database must be opened first".to_string(),
            ));
        };

        let connection = if let Some(page_codec) = &self.config.page_codec {
            db.connect(
                ConnectOpts::new(SessionRole::Superuser).with_page_codec(page_codec.clone()),
            )?
        } else {
            // Parse encryption key if configured - needed at connect time
            // which sets up encryption context before reading pages.
            let encryption_key = if let Some(ref encryption_opts) = self.config.encryption {
                Some(EncryptionKey::from_hex_string(&encryption_opts.hexkey)?)
            } else {
                None
            };
            db.connect(
                ConnectOpts::new(SessionRole::Superuser).with_encryption_key(encryption_key),
            )?
        };

        Ok(ZefirConnection::new(&self.config, connection))
    }

    /// helper method to get C raw container with ZefirDatabase instance
    /// this method is used in the capi wrappers
    pub fn to_capi(self: Arc<Self>) -> *mut capi::c::zefirdb_database_t {
        Arc::into_raw(self) as *mut capi::c::zefirdb_database_t
    }

    /// helper method to restore ZefirDatabase ref from C raw container
    /// this method is used in the capi wrappers
    ///
    /// # Safety
    /// value must be a pointer returned from [Self::to_capi] method
    pub unsafe fn ref_from_capi<'a>(
        value: *const capi::c::zefirdb_database_t,
    ) -> Result<&'a Self, ZefirDBError> {
        if value.is_null() {
            Err(ZefirDBError::Misuse("got null pointer".to_string()))
        } else {
            Ok(&*(value as *const Self))
        }
    }

    /// helper method to restore ZefirDatabase instance from C raw container
    /// this method is used in the capi wrappers
    ///
    /// # Safety
    /// value must be a pointer returned from [Self::to_capi] method
    pub unsafe fn arc_from_capi(value: *const capi::c::zefirdb_database_t) -> Arc<Self> {
        Arc::from_raw(value as *const Self)
    }
}

struct CachedStatement {
    program: Arc<zefirdb_core::PreparedProgram>,
    query_mode: QueryMode,
}

#[derive(Clone)]
pub struct ZefirConnection {
    async_io: bool,
    connection: Arc<Connection>,
    sync_busy: Option<Arc<SyncBusyGate>>,
    shared: Arc<ConnectionShared>,
}

/// The state that a [ZefirConnection] shares with its clones and its
/// statements. One `Arc` holds all of it, so that a new connection makes one
/// allocation for it and a statement keeps one reference to it.
struct ConnectionShared {
    /// Guards against concurrent use of the connection. All statements of the
    /// connection use it, because they all change the state of one `Connection`.
    concurrent_guard: ConcurrentGuard,
    cached_statements: Mutex<HashMap<String, Arc<CachedStatement>>>,
    /// Weak refs to every statement handle created by this connection, keyed
    /// by a monotonic ID. Statements remove themselves on drop, so this map
    /// only ever contains live entries. `close()` upgrades each remaining
    /// handle and sets it to `None` to release `Arc<Connection>` → `Arc<Database>`.
    stmts: Mutex<HashMap<usize, Weak<Mutex<Option<Statement>>>>>,
    next_stmt_id: AtomicUsize,
}

impl ZefirConnection {
    pub fn new(config: &ZefirDatabaseConfig, connection: Arc<Connection>) -> Arc<Self> {
        Self::new_with_sync_busy(config, connection, None)
    }

    pub fn new_with_sync_busy(
        config: &ZefirDatabaseConfig,
        connection: Arc<Connection>,
        sync_busy: Option<Arc<SyncBusyGate>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            async_io: config.async_io,
            connection,
            sync_busy,
            shared: Arc::new(ConnectionShared {
                concurrent_guard: ConcurrentGuard::new(),
                cached_statements: Mutex::new(HashMap::new()),
                stmts: Mutex::new(HashMap::new()),
                next_stmt_id: AtomicUsize::new(0),
            }),
        })
    }

    fn sync_operation_active(&self) -> bool {
        sync_operation_active(self.sync_busy.as_ref(), &self.connection)
    }

    fn map_sync_transient_error(&self, error: ZefirError) -> ZefirDBError {
        map_sync_transient_error(self.sync_busy.as_ref(), error)
    }
    /// Set busy timeout for the connection
    pub fn set_busy_timeout(&self, duration: Duration) {
        self.connection.set_busy_timeout(duration);
    }
    /// Request interruption of the statement currently running on this connection.
    /// Mirrors `sqlite3_interrupt`: the in-flight `step`/`execute` aborts with an
    /// `Interrupt` error. Safe to call from another thread. If no statement is
    /// active the request is ignored.
    pub fn interrupt(&self) {
        self.connection.interrupt();
    }
    /// Invoke `handler` approximately every `ops` virtual machine instructions
    /// while a statement runs on this connection. A handler that returns
    /// `true` interrupts the statement. `None` or `ops == 0` removes it.
    pub fn set_progress_handler(
        &self,
        ops: u64,
        handler: Option<Box<dyn Fn() -> bool + Send + Sync>>,
    ) {
        self.connection.set_progress_handler(ops, handler);
    }
    /// Set the maximum wall-clock duration a single statement is allowed to run
    /// before it is interrupted. `Duration::ZERO` disables the timeout.
    pub fn set_query_timeout(&self, duration: Duration) {
        self.connection.set_query_timeout(duration);
    }
    /// Get the current per-statement query timeout (`Duration::ZERO` when disabled).
    pub fn get_query_timeout(&self) -> Duration {
        Duration::from_millis(self.connection.get_query_timeout_ms())
    }
    pub fn get_auto_commit(&self) -> bool {
        self.connection.get_auto_commit()
    }
    pub fn last_insert_rowid(&self) -> i64 {
        self.connection.last_insert_rowid()
    }
    /// See `zefirdb_core::Connection::materialized_view_chosen_value_collations`.
    /// For test oracles only.
    #[cfg(feature = "test_helper")]
    pub fn materialized_view_chosen_value_collations(
        &self,
        view_name: &str,
    ) -> Result<Vec<Option<String>>, ZefirDBError> {
        Ok(self
            .connection
            .materialized_view_chosen_value_collations(view_name)?)
    }

    #[expect(clippy::too_many_arguments)]
    pub fn register_external_scalar_function(
        &self,
        name: String,
        argc: i32,
        deterministic: bool,
        context: usize,
        callback: ScalarFunction,
        context_destructor: Option<ContextDestructor>,
        value_destructor: Option<ValueDestructor>,
    ) -> Result<(), ZefirDBError> {
        let name = CString::new(name).map_err(|err| {
            ZefirDBError::Misuse(format!(
                "external scalar function name contains interior NUL: {err}"
            ))
        })?;
        let api = unsafe { self.connection._build_zefirdb_ext() };
        let result = unsafe {
            (api.register_scalar_function)(
                api.ctx,
                name.as_ptr(),
                argc,
                deterministic,
                context,
                callback,
                context_destructor,
                value_destructor,
            )
        };
        unsafe { self.connection._free_extension_ctx(api) };
        result_code_to_result(result, "register external scalar function")
    }

    #[expect(clippy::too_many_arguments)]
    pub fn register_external_aggregate_function(
        &self,
        name: String,
        argc: i32,
        context: usize,
        init: InitAggFunction,
        step: StepFunction,
        finalize: FinalizeFunction,
        context_destructor: Option<ContextDestructor>,
        aggregate_destructor: Option<ContextDestructor>,
        value_destructor: Option<ValueDestructor>,
    ) -> Result<(), ZefirDBError> {
        let name = CString::new(name).map_err(|err| {
            ZefirDBError::Misuse(format!(
                "external aggregate function name contains interior NUL: {err}"
            ))
        })?;
        let api = unsafe { self.connection._build_zefirdb_ext() };
        let result = unsafe {
            (api.register_aggregate_function)(
                api.ctx,
                name.as_ptr(),
                argc,
                context,
                init,
                step,
                finalize,
                context_destructor,
                aggregate_destructor,
                value_destructor,
            )
        };
        unsafe { self.connection._free_extension_ctx(api) };
        result_code_to_result(result, "register external aggregate function")
    }

    pub fn unregister_external_function(&self, name: &str) -> Result<(), ZefirDBError> {
        let name = CString::new(name).map_err(|err| {
            ZefirDBError::Misuse(format!(
                "external function name contains interior NUL: {err}"
            ))
        })?;
        let api = unsafe { self.connection._build_zefirdb_ext() };
        let result = unsafe { (api.unregister_function)(api.ctx, name.as_ptr()) };
        unsafe { self.connection._free_extension_ctx(api) };
        result_code_to_result(result, "unregister external function")
    }

    pub fn register_external_collation(
        &self,
        name: String,
        context: usize,
        callback: zefirdb_core::ContextCollationFunction,
        context_destructor: Option<ContextDestructor>,
    ) {
        self.connection
            .register_external_collation(name, context, callback, context_destructor);
    }

    pub fn unregister_external_collation(&self, name: &str) {
        self.connection.unregister_external_collation(name);
    }

    pub fn set_load_extension_enabled(&self, enabled: bool) {
        self.connection.set_load_extension_enabled(enabled);
    }

    #[cfg(not(target_family = "wasm"))]
    pub fn load_extension(&self, path: &str) -> Result<(), ZefirDBError> {
        zefirdb_core::resolve_ext_path(path)
            .and_then(|path| self.connection.load_extension(path))
            .map_err(ZefirDBError::from)
    }

    /// prepares single SQL statement
    pub fn prepare_single(
        &self,
        sql: impl AsRef<str>,
    ) -> Result<Box<ZefirStatement>, ZefirDBError> {
        if self.sync_operation_active() {
            return Err(sync_busy_error());
        }
        let statement = self
            .connection
            .prepare(sql)
            .map_err(|error| self.map_sync_transient_error(error))?;
        Ok(self.new_statement(statement))
    }

    /// Prepare a statement from the provided SQL string and cache it for future use.
    pub fn prepare_cached(
        &self,
        sql: impl AsRef<str>,
    ) -> Result<Box<ZefirStatement>, ZefirDBError> {
        if self.sync_operation_active() {
            return Err(sync_busy_error());
        }
        let sql_str = sql.as_ref();

        // Check if we have a cached version
        if let Some(cached) = self.shared.cached_statements.lock().unwrap().get(sql_str) {
            if cached.program.is_compatible_with(&self.connection) {
                let program = zefirdb_core::Program::from_prepared(cached.program.clone());
                let statement = Statement::new(
                    program,
                    self.connection.clone(),
                    self.connection.get_pager(),
                    cached.query_mode,
                    0,
                )?;
                return Ok(self.new_statement(statement));
            }
        }

        // Not cached, prepare it fresh
        let statement = self
            .connection
            .prepare(sql_str)
            .map_err(|error| self.map_sync_transient_error(error))?;

        // Cache it for future use
        let cached = Arc::new(CachedStatement {
            program: statement.get_program().prepared().clone(),
            query_mode: statement.get_query_mode(),
        });
        self.shared
            .cached_statements
            .lock()
            .unwrap()
            .insert(sql_str.to_string(), cached);

        Ok(self.new_statement(statement))
    }

    /// prepares first SQL statement from the string and return prepared statement and position after the end of the parsed statement
    /// this method can be useful if SDK provides an execute(...) method which run all statements from the provided input in sequence
    pub fn prepare_first(
        &self,
        sql: impl AsRef<str>,
    ) -> Result<Option<(Box<ZefirStatement>, usize)>, ZefirDBError> {
        if self.sync_operation_active() {
            return Err(sync_busy_error());
        }
        match self
            .connection
            .consume_stmt(sql)
            .map_err(|error| self.map_sync_transient_error(error))?
        {
            Some((statement, position)) => Ok(Some((self.new_statement(statement), position))),
            None => Ok(None),
        }
    }

    /// close the connection preventing any further operations executed over it
    /// SAFETY: caller must guarantee that no ongoing operations are running over connection before calling close(...) method
    pub fn close(&self) -> Result<(), ZefirDBError> {
        // Finalize all outstanding statements to release their Arc chain:
        // Statement → Program → Arc<Connection> → Arc<Database>.
        // Without this, un-finalized statements keep the Database alive in
        // DATABASE_MANAGER, causing stale databases after file renames.
        let mut stmts = self.shared.stmts.lock().unwrap();
        for (_id, weak) in stmts.drain() {
            if let Some(handle) = weak.upgrade() {
                // Setting to None drops the zefirdb_core::Statement,
                // releasing Arc<Connection> → Arc<Database>.
                *handle.lock().unwrap() = None;
            }
        }
        self.connection.close()?;
        Ok(())
    }

    /// low-level method used only by the Rust SDK
    pub fn cacheflush(&self) -> Result<(), ZefirDBError> {
        let completions = self.connection.cacheflush()?;
        let pager = self.connection.get_pager();
        for c in completions {
            pager.io.wait_for_completion(c)?;
        }
        Ok(())
    }

    /// helper method to get C raw container to the ZefirConnection instance
    /// this method is used in the capi wrappers
    pub fn to_capi(self: Arc<Self>) -> *mut capi::c::zefirdb_connection_t {
        Arc::into_raw(self) as *mut capi::c::zefirdb_connection_t
    }

    /// helper method to restore ZefirConnection ref from C raw container
    /// this method is used in the capi wrappers
    ///
    /// # Safety
    /// value must be a pointer returned from [Self::to_capi] method
    pub unsafe fn ref_from_capi<'a>(
        value: *const capi::c::zefirdb_connection_t,
    ) -> Result<&'a Self, ZefirDBError> {
        if value.is_null() {
            Err(ZefirDBError::Misuse("got null pointer".to_string()))
        } else {
            Ok(&*(value as *const Self))
        }
    }

    /// helper method to restore ZefirConnection instance from C raw container
    /// this method is used in the capi wrappers
    ///
    /// # Safety
    /// value must be a pointer returned from [Self::to_capi] method
    pub unsafe fn arc_from_capi(value: *const capi::c::zefirdb_connection_t) -> Arc<Self> {
        Arc::from_raw(value as *const Self)
    }

    /// Wrap a prepared statement of this connection and register its handle.
    /// The statement removes itself from the registry on drop via its
    /// `stmt_id` and its reference to the shared state of the connection.
    fn new_statement(&self, statement: Statement) -> Box<ZefirStatement> {
        let handle: StatementHandle = Arc::new(Mutex::new(Some(statement)));
        let stmt_id = self.shared.next_stmt_id.fetch_add(1, Ordering::Relaxed);
        self.shared
            .stmts
            .lock()
            .unwrap()
            .insert(stmt_id, Arc::downgrade(&handle));
        Box::new(ZefirStatement {
            async_io: self.async_io,
            sync_busy: self.sync_busy.clone(),
            handle,
            stmt_id,
            shared: self.shared.clone(),
        })
    }
}

/// Shared ownership of a `zefirdb_core::Statement` that can be explicitly finalized.
/// When the inner `Option` is set to `None`, the statement is considered finalized
/// and all operations on it will return errors / defaults.
type StatementHandle = Arc<Mutex<Option<Statement>>>;

const FINALIZED_ERR: &str = "statement has been finalized";

/// Advance one step of a statement's execution.
/// Factored out of `ZefirStatement` so it can be called while holding
/// the `StatementHandle` lock without re-entrancy issues.
fn step_inner(
    stmt: &mut Statement,
    async_io: bool,
    waker: Option<&Waker>,
    sync_busy: Option<&Arc<SyncBusyGate>>,
) -> Result<ZefirStatusCode, ZefirDBError> {
    loop {
        let result = if let Some(waker) = waker {
            stmt.step_with_waker(waker)
        } else {
            stmt.step()
        };
        let result = result.map_err(|error| map_sync_transient_error(sync_busy, error))?;
        return match result {
            StepResult::Done => Ok(ZefirStatusCode::Done),
            StepResult::Row => Ok(ZefirStatusCode::Row),
            StepResult::Busy => Err(ZefirDBError::Busy("database is locked".to_string())),
            StepResult::Interrupt => Err(ZefirDBError::Interrupt("interrupted".to_string())),
            StepResult::IO | StepResult::Yield | StepResult::Sleep { .. } => {
                if async_io {
                    Ok(ZefirStatusCode::Io)
                } else {
                    stmt._io()
                        .step()
                        .map_err(|error| map_sync_transient_error(sync_busy, error))?;
                    continue;
                }
            }
        };
    }
}

pub struct ZefirStatement {
    async_io: bool,
    sync_busy: Option<Arc<SyncBusyGate>>,
    pub(crate) handle: StatementHandle,
    stmt_id: usize,
    shared: Arc<ConnectionShared>,
}

impl Drop for ZefirStatement {
    fn drop(&mut self) {
        self.shared.stmts.lock().unwrap().remove(&self.stmt_id);
        let statement = self.handle.lock().unwrap().take();
        if let Some(statement) = statement {
            self.shared.concurrent_guard.drop_statement(statement);
        }
    }
}

#[derive(Debug, Clone)]
pub struct ZefirExecutionResult {
    pub status: ZefirStatusCode,
    pub rows_changed: u64,
}

impl ZefirStatement {
    /// return amount of row modifications (insert/delete operations) made by the most recent executed statement
    pub fn n_change(&self) -> i64 {
        let handle = self.handle.lock().unwrap();
        match handle.as_ref() {
            Some(stmt) => stmt.n_change(),
            None => 0,
        }
    }
    /// returns parameters count for the statement
    pub fn parameters_count(&self) -> usize {
        let handle = self.handle.lock().unwrap();
        match handle.as_ref() {
            Some(stmt) => stmt.parameters_count(),
            None => 0,
        }
    }
    /// Returns the name of the parameter at the given 1-based index,
    /// including its SQL prefix (e.g. `:name`, `@name`, `$name`).
    /// Returns None for positional-only (`?`) parameters or out-of-range indices.
    pub fn parameter_name(&self, index: usize) -> Option<String> {
        let handle = self.handle.lock().unwrap();
        let stmt = handle.as_ref()?;
        let index = index.try_into().ok()?;
        stmt.parameters().name(index)
    }
    /// binds positional parameter at the corresponding index (1-based)
    pub fn bind_positional(
        &mut self,
        index: usize,
        value: zefirdb_core::Value,
    ) -> Result<(), ZefirDBError> {
        let mut handle = self.handle.lock().unwrap();
        let stmt = handle
            .as_mut()
            .ok_or_else(|| ZefirDBError::Misuse(FINALIZED_ERR.to_string()))?;
        let Ok(index) = index.try_into() else {
            return Err(ZefirDBError::Misuse(
                "bind index must be non-zero".to_string(),
            ));
        };
        if !stmt.parameters().has_slot(index) {
            return Err(ZefirDBError::Misuse(format!(
                "bind index {index} is out of bounds"
            )));
        }
        stmt.bind_at(index, value)?;
        Ok(())
    }
    /// named parameter position.
    ///
    /// The name must include the SQL placeholder prefix, e.g. `:name`, `@name`, `$name`, or `?1`.
    pub fn named_position(&mut self, name: impl AsRef<str>) -> Result<usize, ZefirDBError> {
        let handle = self.handle.lock().unwrap();
        let stmt = handle
            .as_ref()
            .ok_or_else(|| ZefirDBError::Misuse(FINALIZED_ERR.to_string()))?;
        let name = name.as_ref();
        if let Some(index) = stmt.parameter_index(name) {
            return Ok(index.into());
        }

        if name.starts_with('?') {
            let maybe_index = name
                .strip_prefix('?')
                .and_then(|value| value.parse::<usize>().ok())
                .and_then(|value| value.try_into().ok());
            if let Some(index) = maybe_index {
                if stmt.parameters().is_indexed(index) {
                    return Ok(index.into());
                }
            }
        }

        Err(ZefirDBError::Error(format!(
            "named parameter {name} not found"
        )))
    }
    /// make one execution step of the statement
    /// method returns [ZefirStatusCode::Done] if execution is finished
    /// method returns [ZefirStatusCode::Row] if execution generated a row
    /// method returns [ZefirStatusCode::Io] if async_io was set and execution needs IO in order to make progress
    #[inline]
    pub fn step(&mut self, waker: Option<&Waker>) -> Result<ZefirStatusCode, ZefirDBError> {
        let shared = self.shared.clone();
        let _guard = shared.concurrent_guard.try_use()?;
        let mut handle = self.handle.lock().unwrap();
        let stmt = handle
            .as_mut()
            .ok_or_else(|| ZefirDBError::Misuse(FINALIZED_ERR.to_string()))?;
        if sync_operation_active(self.sync_busy.as_ref(), stmt.get_connection()) {
            return Err(sync_busy_error());
        }
        step_inner(stmt, self.async_io, waker, self.sync_busy.as_ref())
    }

    /// execute statement to completion
    /// method returns [ZefirStatusCode::Done] if execution completed
    /// method returns [ZefirStatusCode::Io] if async_io was set and execution needs IO in order to make progress
    pub fn execute(&mut self, waker: Option<&Waker>) -> Result<ZefirExecutionResult, ZefirDBError> {
        let shared = self.shared.clone();
        let _guard = shared.concurrent_guard.try_use()?;
        let mut handle = self.handle.lock().unwrap();
        let stmt = handle
            .as_mut()
            .ok_or_else(|| ZefirDBError::Misuse(FINALIZED_ERR.to_string()))?;
        if sync_operation_active(self.sync_busy.as_ref(), stmt.get_connection()) {
            return Err(sync_busy_error());
        }

        loop {
            let status = step_inner(stmt, self.async_io, waker, self.sync_busy.as_ref())?;
            if status == ZefirStatusCode::Row {
                continue;
            } else if status == ZefirStatusCode::Io {
                return Ok(ZefirExecutionResult {
                    status,
                    rows_changed: 0,
                });
            } else if status == ZefirStatusCode::Done {
                return Ok(ZefirExecutionResult {
                    status: ZefirStatusCode::Done,
                    rows_changed: stmt.n_change() as u64,
                });
            }
            return Err(ZefirDBError::Error(format!(
                "internal error: unexpected status code: {status:?}",
            )));
        }
    }
    /// run iteration of the IO backend
    pub fn run_io(&self) -> Result<(), ZefirDBError> {
        let handle = self.handle.lock().unwrap();
        let stmt = handle
            .as_ref()
            .ok_or_else(|| ZefirDBError::Misuse(FINALIZED_ERR.to_string()))?;
        stmt._io().step()?;
        Ok(())
    }
    /// get row value as an owned Value
    #[inline]
    pub fn row_value(&self, index: usize) -> Result<zefirdb_core::Value, ZefirDBError> {
        let handle = self.handle.lock().unwrap();
        let stmt = handle
            .as_ref()
            .ok_or_else(|| ZefirDBError::Misuse(FINALIZED_ERR.to_string()))?;
        if sync_operation_active(self.sync_busy.as_ref(), stmt.get_connection()) {
            return Err(sync_busy_error());
        }
        let Some(row) = stmt.row() else {
            return Err(ZefirDBError::Misuse("statement holds no row".to_string()));
        };
        if index >= row.len() {
            return Err(ZefirDBError::Misuse(
                "attempt to access row value out of bounds".to_string(),
            ));
        }
        Ok(row
            .get_value(index)
            .as_value_ref()
            .to_owned()
            .map_err(ZefirError::from)?)
    }
    /// returns true if the statement does not write to the database, like sqlite3_stmt_readonly
    pub fn is_readonly(&self) -> bool {
        let handle = self.handle.lock().unwrap();
        match handle.as_ref() {
            Some(stmt) => stmt.get_program().is_readonly(),
            None => true,
        }
    }
    /// returns column count
    pub fn column_count(&self) -> usize {
        let handle = self.handle.lock().unwrap();
        match handle.as_ref() {
            Some(stmt) => stmt.num_columns(),
            None => 0,
        }
    }
    /// returns column name
    pub fn column_name(&self, index: usize) -> Result<String, ZefirDBError> {
        let handle = self.handle.lock().unwrap();
        let stmt = handle
            .as_ref()
            .ok_or_else(|| ZefirDBError::Misuse(FINALIZED_ERR.to_string()))?;
        if index >= stmt.num_columns() {
            return Err(ZefirDBError::Misuse(
                "column index out of bounds".to_string(),
            ));
        }
        Ok(stmt.get_column_name(index).into_owned())
    }
    /// returns column declared type (e.g. "INTEGER", "TEXT", "DATETIME", etc.)
    pub fn column_decltype(&self, index: usize) -> Option<String> {
        let handle = self.handle.lock().unwrap();
        let stmt = handle.as_ref()?;
        if index >= stmt.num_columns() {
            return None;
        }
        stmt.get_column_decltype(index)
    }

    /// finalize statement execution
    /// this method must be called in the end of statement execution (either successfull or not)
    pub fn finalize(&mut self, waker: Option<&Waker>) -> Result<ZefirStatusCode, ZefirDBError> {
        let shared = self.shared.clone();
        let _guard = shared.concurrent_guard.try_use()?;
        let mut handle = self.handle.lock().unwrap();
        if let Some(stmt) = handle.as_mut() {
            // Finish a statement only after it has returned a row, so that an
            // `INSERT ... RETURNING` whose rows were not all read still commits. A statement
            // that stopped earlier, for example on Busy, must not run further: dropping it
            // below rolls it back, as `sqlite3_finalize` would.
            while stmt.has_returned_row() && stmt.execution_state().is_running() {
                let status = step_inner(stmt, self.async_io, waker, None)?;
                if status == ZefirStatusCode::Io {
                    return Ok(status);
                }
            }
        }
        // Drop the inner statement to release the Arc chain
        *handle = None;
        Ok(ZefirStatusCode::Done)
    }
    /// reset internal statement state and bindings
    pub fn reset(&mut self) -> Result<(), ZefirDBError> {
        // Resetting a running statement can roll back the transaction of the connection.
        let shared = self.shared.clone();
        let _guard = shared.concurrent_guard.try_use()?;
        let mut handle = self.handle.lock().unwrap();
        let stmt = handle
            .as_mut()
            .ok_or_else(|| ZefirDBError::Misuse(FINALIZED_ERR.to_string()))?;
        stmt.reset()?;
        stmt.clear_bindings();
        Ok(())
    }

    /// helper method to get C raw container to the ZefirStatement instance
    /// this method is used in the capi wrappers
    pub fn to_capi(self: Box<Self>) -> *mut capi::c::zefirdb_statement_t {
        Box::into_raw(self) as *mut capi::c::zefirdb_statement_t
    }

    /// helper method to restore ZefirStatement ref from C raw container
    /// this method is used in the capi wrappers
    ///
    /// # Safety
    /// value must be a pointer returned from [Self::to_capi] method
    pub unsafe fn ref_from_capi<'a>(
        value: *const capi::c::zefirdb_statement_t,
    ) -> Result<&'a mut Self, ZefirDBError> {
        if value.is_null() {
            Err(ZefirDBError::Misuse("got null pointer".to_string()))
        } else {
            Ok(&mut *(value as *mut Self))
        }
    }

    /// helper method to restore ZefirStatement instance from C raw container
    /// this method is used in the capi wrappers
    ///
    /// # Safety
    /// value must be a pointer returned from [Self::to_capi] method
    pub unsafe fn box_from_capi(value: *const capi::c::zefirdb_statement_t) -> Box<Self> {
        Box::from_raw(value as *mut Self)
    }
}

#[cfg(test)]
mod tests {
    use super::{c, CApiPageCodec};
    use crate::{
        rsapi::{
            OpenFlags, ZefirDBError, ZefirDatabase, ZefirDatabaseConfig, ZefirStatusCode,
            FINALIZED_ERR,
        },
        IoBackend,
    };
    use std::{
        ffi::{c_char, c_void},
        mem::MaybeUninit,
        sync::Arc,
    };
    use zefirdb_core::{
        PageCodec, PageCodecContext, PageCodecHeaderInfo, PageCodecId, Value, ZefirError,
    };

    #[test]
    fn structured_constraint_errors_keep_sqlite_codes() {
        for kind in [
            zefirdb_core::ConstraintKind::PrimaryKey,
            zefirdb_core::ConstraintKind::Unique,
            zefirdb_core::ConstraintKind::ForeignKey,
            zefirdb_core::ConstraintKind::NotNull,
            zefirdb_core::ConstraintKind::Check,
            zefirdb_core::ConstraintKind::Trigger,
            zefirdb_core::ConstraintKind::Datatype,
            zefirdb_core::ConstraintKind::Other,
        ] {
            let error = ZefirError::ConstraintViolation(Box::new(
                zefirdb_core::ConstraintViolation::new(kind, "constraint message".to_string()),
            ));
            let error = ZefirDBError::from(error);
            assert!(
                matches!(&error, ZefirDBError::Constraint(message) if message == "constraint message"),
                "{kind:?}: {error:?}"
            );
            assert!(matches!(
                error.to_capi_code(),
                c::zefirdb_status_code_t::ZEFIRDB_CONSTRAINT
            ));
        }
    }

    #[test]
    fn datatype_mismatch_has_its_own_status_code() {
        let error = ZefirDBError::from(ZefirError::DatatypeMismatch);
        assert!(
            matches!(&error, ZefirDBError::Mismatch(message) if message == "datatype mismatch"),
            "{error:?}"
        );
        assert_eq!(
            error.to_capi_code(),
            c::zefirdb_status_code_t::ZEFIRDB_MISMATCH
        );
    }

    #[test]
    fn commit_dependency_abort_requires_transaction_retry() {
        for error in [
            ZefirDBError::from(ZefirError::CommitDependencyAborted),
            ZefirDBError::from(Box::new(ZefirError::CommitDependencyAborted)),
        ] {
            assert!(matches!(error, ZefirDBError::BusySnapshot(_)), "{error:?}");
            assert!(matches!(
                error.to_capi_code(),
                c::zefirdb_status_code_t::ZEFIRDB_BUSY_SNAPSHOT
            ));
            assert!(error.to_string().contains("Commit dependency aborted"));
        }
    }

    fn config_with_features(features: Option<&str>) -> ZefirDatabaseConfig {
        ZefirDatabaseConfig {
            path: ":memory:".to_string(),
            experimental_features: features.map(str::to_string),
            async_io: false,
            encryption: None,
            vfs: IoBackend::Default,
            io: None,
            db_file: None,
            page_codec: None,
            open_flags: OpenFlags::default(),
        }
    }

    #[test]
    fn capi_page_codec_does_not_read_c_struct_padding() {
        unsafe extern "C" fn transform(
            _ctx: *mut c_void,
            _page_no: u32,
            _location: c::zefirdb_codec_location_t,
            _input: *const u8,
            _input_len: usize,
            _output: *mut u8,
            _output_len: usize,
            _error: *mut *const c_char,
        ) -> i32 {
            0
        }

        let mut codec = MaybeUninit::<c::zefirdb_page_codec_v1_t>::uninit();
        let codec = codec.as_mut_ptr();
        unsafe {
            std::ptr::addr_of_mut!((*codec).abi_version).write(1);
            std::ptr::addr_of_mut!((*codec).ctx).write(std::ptr::null_mut());
            std::ptr::addr_of_mut!((*codec).reserved_space).write(16);
            std::ptr::addr_of_mut!((*codec).codec_id).write([1; 16]);
            std::ptr::addr_of_mut!((*codec).destroy).write(None);
            std::ptr::addr_of_mut!((*codec).probe_header).write(None);
            std::ptr::addr_of_mut!((*codec).decode_page).write(Some(transform));
            std::ptr::addr_of_mut!((*codec).encode_page).write(Some(transform));

            let codec = CApiPageCodec::from_capi(codec).unwrap();
            assert_eq!(codec.inner.raw.codec_id, [1; 16]);
            assert_eq!(codec.inner.raw.reserved_space, 16);
        }
    }

    #[derive(Debug)]
    struct XorPageCodec {
        mask: u8,
        reserved_bytes: u8,
    }

    impl XorPageCodec {
        fn transform(&self, page: &[u8], output: &mut [u8]) {
            for (input, output) in page.iter().zip(output.iter_mut()) {
                *output = *input ^ self.mask;
            }
        }

        fn stable_config_fingerprint(&self) -> [u8; 16] {
            fn mix(mut hash: u64, byte: u8) -> u64 {
                hash ^= byte as u64;
                hash.wrapping_mul(0x0000_0100_0000_01b3)
            }

            let mut hash1 = 0xcbf2_9ce4_8422_2325;
            for byte in b"zefirdb-sdk-xor-page-codec-v1" {
                hash1 = mix(hash1, *byte);
            }
            hash1 = mix(hash1, b'm');
            hash1 = mix(hash1, self.mask);
            hash1 = mix(hash1, b'r');
            hash1 = mix(hash1, self.reserved_bytes);

            let mut hash2 = 0x9ae1_6a3b_2f90_404f;
            for byte in b"zefirdb-sdk-xor-page-codec-v1".iter().rev() {
                hash2 = mix(hash2, *byte);
            }
            hash2 = mix(hash2, b'r');
            hash2 = mix(hash2, self.reserved_bytes);
            hash2 = mix(hash2, b'm');
            hash2 = mix(hash2, self.mask);

            let mut id = [0; 16];
            id[..8].copy_from_slice(&hash1.to_le_bytes());
            id[8..].copy_from_slice(&hash2.to_le_bytes());
            id
        }
    }

    impl PageCodec for XorPageCodec {
        fn codec_id(&self) -> PageCodecId {
            PageCodecId::new(self.stable_config_fingerprint())
        }

        fn bootstrap_page_info(
            &self,
            raw_page1_prefix: &[u8],
        ) -> zefirdb_core::Result<PageCodecHeaderInfo> {
            if raw_page1_prefix.len() < 21 {
                return Err(ZefirError::NotADB);
            }

            let decoded_magic = raw_page1_prefix[..16]
                .iter()
                .map(|byte| byte ^ self.mask)
                .collect::<Vec<_>>();
            if decoded_magic.as_slice() != b"SQLite format 3\0" {
                return Err(ZefirError::NotADB);
            }

            let ps_raw = u16::from_be_bytes([
                raw_page1_prefix[16] ^ self.mask,
                raw_page1_prefix[17] ^ self.mask,
            ]);
            let page_size = if ps_raw == 1 { 65536 } else { ps_raw as usize };
            Ok(PageCodecHeaderInfo {
                page_size,
                reserved_space: raw_page1_prefix[20] ^ self.mask,
            })
        }

        fn required_reserved_bytes(&self) -> u8 {
            self.reserved_bytes
        }

        fn encode_page(
            &self,
            _context: PageCodecContext,
            page: &[u8],
            output: &mut [u8],
        ) -> zefirdb_core::Result<()> {
            self.transform(page, output);
            Ok(())
        }

        fn decode_page(
            &self,
            _context: PageCodecContext,
            page: &[u8],
            output: &mut [u8],
        ) -> zefirdb_core::Result<()> {
            self.transform(page, output);
            Ok(())
        }
    }

    #[test]
    pub fn page_codec_id_tracks_full_test_codec_configuration() {
        let base = XorPageCodec {
            mask: 0xa5,
            reserved_bytes: 1,
        }
        .codec_id();
        let different_mask = XorPageCodec {
            mask: 0x5a,
            reserved_bytes: 1,
        }
        .codec_id();
        let different_reserved_bytes = XorPageCodec {
            mask: 0xa5,
            reserved_bytes: 2,
        }
        .codec_id();

        assert_ne!(base, different_mask);
        assert_ne!(base, different_reserved_bytes);
    }

    fn open_database_with_page_codec(path: &str, codec: Arc<dyn PageCodec>) -> Arc<ZefirDatabase> {
        let db = ZefirDatabase::new(ZefirDatabaseConfig {
            path: path.to_string(),
            experimental_features: None,
            async_io: false,
            encryption: None,
            vfs: IoBackend::Default,
            io: None,
            db_file: None,
            page_codec: Some(codec),
            open_flags: OpenFlags::default(),
        });
        let result = db.open().unwrap();
        assert!(!result.is_io());
        db
    }

    #[test]
    pub fn database_opts_maps_experimental_features() {
        // No features -> all defaults.
        assert_eq!(
            config_with_features(None).database_opts(),
            zefirdb_core::DatabaseOpts::new()
        );

        // Each token toggles its corresponding flag.
        let opts = config_with_features(Some(
            "views,index_method,custom_types,autovacuum,vacuum,encryption,attach,multiprocess_wal,without_rowid",
        ))
        .database_opts();
        assert!(opts.enable_views);
        assert!(opts.enable_index_method);
        assert!(opts.enable_custom_types);
        assert!(opts.enable_autovacuum);
        assert!(opts.enable_vacuum);
        assert!(opts.enable_encryption);
        assert!(opts.enable_attach);
        assert!(opts.enable_multiprocess_wal);
        assert!(opts.enable_without_rowid);

        // Whitespace is trimmed; `strict`, `generated_columns` and unknown names are ignored.
        let opts = config_with_features(Some(" views , strict , unknown_one ")).database_opts();
        assert!(opts.enable_views);
        assert_eq!(
            config_with_features(Some("strict,generated_columns,unknown")).database_opts(),
            zefirdb_core::DatabaseOpts::new()
        );
    }

    #[test]
    pub fn page_codec_is_applied_to_sdk_connections() {
        let temp_file = tempfile::NamedTempFile::new().unwrap();
        let db_path = temp_file.path().to_str().unwrap();
        let codec: Arc<dyn PageCodec> = Arc::new(XorPageCodec {
            mask: 0xa5,
            reserved_bytes: 1,
        });

        {
            let db = open_database_with_page_codec(db_path, codec.clone());
            let conn = db.connect().unwrap();

            let mut stmt = conn
                .prepare_single("CREATE TABLE test (id INTEGER PRIMARY KEY, value TEXT)")
                .unwrap();
            assert_eq!(stmt.execute(None).unwrap().status, ZefirStatusCode::Done);

            let mut stmt = conn
                .prepare_single("INSERT INTO test (id, value) VALUES (1, 'secret_data')")
                .unwrap();
            assert_eq!(stmt.execute(None).unwrap().status, ZefirStatusCode::Done);

            let mut stmt = conn
                .prepare_single("PRAGMA wal_checkpoint(TRUNCATE)")
                .unwrap();
            assert_eq!(stmt.execute(None).unwrap().status, ZefirStatusCode::Done);
        }

        let raw_database = std::fs::read(db_path).unwrap();
        assert_ne!(&raw_database[..16], b"SQLite format 3\0");

        {
            let db = open_database_with_page_codec(db_path, codec);
            let conn = db.connect().unwrap();

            let mut stmt = conn
                .prepare_single("SELECT value FROM test WHERE id = 1")
                .unwrap();
            assert_eq!(stmt.step(None).unwrap(), ZefirStatusCode::Row);
            assert_eq!(stmt.row_value(0).unwrap().to_text(), Some("secret_data"));
        }
    }

    #[test]
    pub fn page_codec_rejects_multiprocess_wal_through_sdk_open() {
        let db = ZefirDatabase::new(ZefirDatabaseConfig {
            path: ":memory:".to_string(),
            experimental_features: Some("multiprocess_wal".to_string()),
            async_io: false,
            encryption: None,
            vfs: IoBackend::Default,
            io: None,
            db_file: None,
            page_codec: Some(Arc::new(XorPageCodec {
                mask: 0xa5,
                reserved_bytes: 1,
            })),
            open_flags: OpenFlags::default(),
        });

        let error = db.open().unwrap_err();
        match error {
            ZefirDBError::Error(message) => assert_eq!(
                message,
                "external page codecs are not supported with experimental multiprocess WAL"
            ),
            error => panic!("expected multiprocess WAL rejection, got {error:?}"),
        }
    }

    #[test]
    pub fn test_db_concurrent_use() {
        use std::sync::{Arc, Barrier};

        let mut errors = Vec::new();
        for _ in 0..16 {
            let db = ZefirDatabase::new(ZefirDatabaseConfig {
                path: ":memory:".to_string(),
                experimental_features: None,
                async_io: false,
                encryption: None,
                vfs: IoBackend::Default,
                io: None,
                db_file: None,
                page_codec: None,
                open_flags: OpenFlags::default(),
            });
            let result = db.open().unwrap();
            assert!(!result.is_io());
            let conn = db.connect().unwrap();
            let stmt1 = conn
                .prepare_single("SELECT * FROM generate_series(1, 100000)")
                .unwrap();
            let stmt2 = conn
                .prepare_single("SELECT * FROM generate_series(1, 100000)")
                .unwrap();

            // Use a barrier to ensure both threads start executing at the same time
            let barrier = Arc::new(Barrier::new(2));
            let mut threads = Vec::new();
            for mut stmt in [stmt1, stmt2] {
                let barrier_clone = Arc::clone(&barrier);
                let thread = std::thread::spawn(move || {
                    barrier_clone.wait();
                    stmt.execute(None)
                });
                threads.push(thread);
            }
            let mut results = Vec::new();
            for thread in threads {
                results.push(thread.join().unwrap());
            }
            assert!(
                !(results[0].is_err() && results[1].is_err()),
                "results: {results:?}",
            );
            if results[0].is_err() || results[1].is_err() {
                errors.push(
                    results[0]
                        .clone()
                        .err()
                        .or(results[1].clone().err())
                        .unwrap(),
                );
            }
        }
        println!("{errors:?}");
        assert!(
            !errors.is_empty(),
            "misuse errors should be very likely with the test setup: {errors:?}"
        );
        assert!(
            errors.iter().all(|e| matches!(e, ZefirDBError::Misuse(_))),
            "all errors must have Misuse code: {errors:?}"
        );
    }

    #[test]
    pub fn test_db_statements_share_connection_guard() {
        let db = ZefirDatabase::new(ZefirDatabaseConfig {
            path: ":memory:".to_string(),
            experimental_features: None,
            async_io: false,
            encryption: None,
            vfs: IoBackend::Default,
            io: None,
            db_file: None,
            page_codec: None,
            open_flags: OpenFlags::default(),
        });
        assert!(!db.open().unwrap().is_io());
        let conn = db.connect().unwrap();
        conn.prepare_single("CREATE TABLE t (x)")
            .unwrap()
            .execute(None)
            .unwrap();
        let sql = "INSERT INTO t VALUES (1)";
        let statements = [
            conn.prepare_single(sql).unwrap(),
            conn.prepare_cached(sql).unwrap(),
            conn.prepare_cached(sql).unwrap(),
            conn.prepare_first(sql).unwrap().unwrap().0,
        ];
        for mut stmt in statements {
            // Another thread that uses the connection holds the guard during its call.
            let token = conn.shared.concurrent_guard.try_use().unwrap();
            assert!(matches!(stmt.step(None), Err(ZefirDBError::Misuse(_))));
            assert!(matches!(stmt.execute(None), Err(ZefirDBError::Misuse(_))));
            assert!(matches!(stmt.reset(), Err(ZefirDBError::Misuse(_))));
            assert!(matches!(stmt.finalize(None), Err(ZefirDBError::Misuse(_))));
            drop(token);
            assert_eq!(stmt.execute(None).unwrap().rows_changed, 1);
            stmt.finalize(None).unwrap();
        }
    }

    #[test]
    pub fn test_db_statement_drop_defers_to_connection_guard() {
        let db = ZefirDatabase::new(ZefirDatabaseConfig {
            path: ":memory:".to_string(),
            experimental_features: None,
            async_io: false,
            encryption: None,
            vfs: IoBackend::Default,
            io: None,
            db_file: None,
            page_codec: None,
            open_flags: OpenFlags::default(),
        });
        assert!(!db.open().unwrap().is_io());
        let conn = db.connect().unwrap();
        conn.prepare_single("CREATE TABLE t (x)")
            .unwrap()
            .execute(None)
            .unwrap();
        let mut stmt = conn
            .prepare_single("INSERT INTO t VALUES (1), (2) RETURNING x")
            .unwrap();
        assert_eq!(stmt.step(None).unwrap(), ZefirStatusCode::Row);
        assert!(conn.connection.is_in_write_tx());

        // Another thread that uses the connection holds the guard during its call. It can
        // wait for the dropping thread, for example for the Python GIL, so drop must not wait.
        let token = conn.shared.concurrent_guard.try_use().unwrap();
        let (dropped_tx, dropped_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            drop(stmt);
            dropped_tx.send(()).unwrap();
        });
        dropped_rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("drop waited for the connection guard");
        // The reset that ends the write transaction must not run during the other call.
        assert!(conn.connection.is_in_write_tx());

        drop(token);
        assert!(!conn.connection.is_in_write_tx());
    }

    #[test]
    pub fn test_db_rsapi_use() {
        let db = ZefirDatabase::new(ZefirDatabaseConfig {
            path: ":memory:".to_string(),
            experimental_features: None,
            async_io: false,
            encryption: None,
            vfs: IoBackend::Default,
            io: None,
            db_file: None,
            page_codec: None,
            open_flags: OpenFlags::default(),
        });
        let result = db.open().unwrap();
        assert!(!result.is_io());
        let conn = db.connect().unwrap();
        let mut stmt = conn
            .prepare_single("SELECT * FROM generate_series(1, 10000)")
            .unwrap();
        assert_eq!(stmt.execute(None).unwrap().status, ZefirStatusCode::Done);
    }

    #[test]
    pub fn test_named_position_requires_prefixed_name() {
        let db = ZefirDatabase::new(ZefirDatabaseConfig {
            path: ":memory:".to_string(),
            experimental_features: None,
            async_io: false,
            encryption: None,
            vfs: IoBackend::Default,
            io: None,
            db_file: None,
            page_codec: None,
            open_flags: OpenFlags::default(),
        });
        let result = db.open().unwrap();
        assert!(!result.is_io());

        let conn = db.connect().unwrap();
        let mut stmt = conn
            .prepare_single("SELECT :new_name, @other_name, $third_name")
            .unwrap();

        assert_eq!(stmt.named_position(":new_name").unwrap(), 1);
        assert!(stmt.named_position("new_name").is_err());
        assert!(stmt.named_position("?1").is_err());

        assert_eq!(stmt.named_position("@other_name").unwrap(), 2);
        assert!(stmt.named_position("other_name").is_err());

        assert_eq!(stmt.named_position("$third_name").unwrap(), 3);
        assert!(stmt.named_position("third_name").is_err());
    }

    #[test]
    pub fn test_bind_positional_rejects_out_of_bounds_index() {
        let db = ZefirDatabase::new(ZefirDatabaseConfig {
            path: ":memory:".to_string(),
            experimental_features: None,
            async_io: false,
            encryption: None,
            vfs: IoBackend::Default,
            io: None,
            db_file: None,
            page_codec: None,
            open_flags: OpenFlags::default(),
        });
        let result = db.open().unwrap();
        assert!(!result.is_io());

        let conn = db.connect().unwrap();
        let mut stmt = conn.prepare_single("SELECT ?1").unwrap();

        stmt.bind_positional(1, Value::from_i64(42)).unwrap();

        let err = stmt.bind_positional(2, Value::from_i64(7)).unwrap_err();
        assert!(matches!(err, ZefirDBError::Misuse(_)));
    }

    #[test]
    pub fn test_execute_update_with_prefixed_named_parameters() {
        let db = ZefirDatabase::new(ZefirDatabaseConfig {
            path: ":memory:".to_string(),
            experimental_features: None,
            async_io: false,
            encryption: None,
            vfs: IoBackend::Default,
            io: None,
            db_file: None,
            page_codec: None,
            open_flags: OpenFlags::default(),
        });
        let result = db.open().unwrap();
        assert!(!result.is_io());

        let conn = db.connect().unwrap();

        let mut create_stmt = conn
            .prepare_single("CREATE TABLE simple (id INTEGER PRIMARY KEY, name TEXT NOT NULL)")
            .unwrap();
        assert_eq!(
            create_stmt.execute(None).unwrap().status,
            ZefirStatusCode::Done
        );

        let mut insert_stmt = conn
            .prepare_single("INSERT INTO simple (name) VALUES ('original_name')")
            .unwrap();
        assert_eq!(
            insert_stmt.execute(None).unwrap().status,
            ZefirStatusCode::Done
        );

        let mut update_stmt = conn
            .prepare_single("UPDATE simple SET name = :new_name WHERE name = :old_name")
            .unwrap();

        let new_name_position = update_stmt.named_position(":new_name").unwrap();
        update_stmt
            .bind_positional(new_name_position, Value::build_text("updated_name"))
            .unwrap();
        let old_name_position = update_stmt.named_position(":old_name").unwrap();
        update_stmt
            .bind_positional(old_name_position, Value::build_text("original_name"))
            .unwrap();

        let update_result = update_stmt.execute(None).unwrap();
        assert_eq!(update_result.status, ZefirStatusCode::Done);
        assert_eq!(update_result.rows_changed, 1);
    }

    #[test]
    pub fn test_execute_update_with_mixed_placeholders() {
        let db = ZefirDatabase::new(ZefirDatabaseConfig {
            path: ":memory:".to_string(),
            experimental_features: None,
            async_io: false,
            encryption: None,
            vfs: IoBackend::Default,
            io: None,
            db_file: None,
            page_codec: None,
            open_flags: OpenFlags::default(),
        });
        let result = db.open().unwrap();
        assert!(!result.is_io());

        let conn = db.connect().unwrap();

        let mut create_stmt = conn
            .prepare_single("CREATE TABLE mixed (id INTEGER PRIMARY KEY, name TEXT NOT NULL, email TEXT, age INTEGER)")
            .unwrap();
        assert_eq!(
            create_stmt.execute(None).unwrap().status,
            ZefirStatusCode::Done
        );

        let mut insert_stmt = conn
            .prepare_single(
                "INSERT INTO mixed (name, email, age) VALUES ('alice', 'alice@old.com', 25)",
            )
            .unwrap();
        assert_eq!(
            insert_stmt.execute(None).unwrap().status,
            ZefirStatusCode::Done
        );

        let mut update_stmt = conn
            .prepare_single("UPDATE mixed SET email = ?, age = :new_age WHERE name = ?")
            .unwrap();

        assert_eq!(update_stmt.named_position("?1").unwrap(), 1);
        assert_eq!(update_stmt.named_position(":new_age").unwrap(), 2);
        assert!(update_stmt.named_position("new_age").is_err());
        assert_eq!(update_stmt.named_position("?3").unwrap(), 3);

        update_stmt
            .bind_positional(1, Value::build_text("alice@new.com"))
            .unwrap();
        let age_position = update_stmt.named_position(":new_age").unwrap();
        update_stmt
            .bind_positional(age_position, Value::from_i64(30))
            .unwrap();
        update_stmt
            .bind_positional(3, Value::build_text("alice"))
            .unwrap();

        let update_result = update_stmt.execute(None).unwrap();
        assert_eq!(update_result.status, ZefirStatusCode::Done);
        assert_eq!(update_result.rows_changed, 1);
    }

    #[test]
    pub fn test_select_named_and_positional_mapping_stays_sql_order() {
        let db = ZefirDatabase::new(ZefirDatabaseConfig {
            path: ":memory:".to_string(),
            experimental_features: None,
            async_io: false,
            encryption: None,
            vfs: IoBackend::Default,
            io: None,
            db_file: None,
            page_codec: None,
            open_flags: OpenFlags::default(),
        });
        let result = db.open().unwrap();
        assert!(!result.is_io());

        let conn = db.connect().unwrap();
        let mut create_stmt = conn
            .prepare_single("CREATE TABLE simple (name TEXT NOT NULL)")
            .unwrap();
        assert_eq!(
            create_stmt.execute(None).unwrap().status,
            ZefirStatusCode::Done
        );

        let mut stmt = conn
            .prepare_single("SELECT :named FROM simple WHERE name = ?")
            .unwrap();

        assert_eq!(stmt.named_position(":named").unwrap(), 1);
        assert!(stmt.named_position("named").is_err());
        assert_eq!(stmt.named_position("?2").unwrap(), 2);
    }

    #[test]
    pub fn test_named_and_indexed_alias_share_slot() {
        let db = ZefirDatabase::new(ZefirDatabaseConfig {
            path: ":memory:".to_string(),
            experimental_features: None,
            async_io: false,
            encryption: None,
            vfs: IoBackend::Default,
            io: None,
            db_file: None,
            page_codec: None,
            open_flags: OpenFlags::default(),
        });
        let result = db.open().unwrap();
        assert!(!result.is_io());

        let conn = db.connect().unwrap();
        let mut stmt = conn
            .prepare_single("SELECT :v AS named_slot, ?1 AS pos_slot")
            .unwrap();

        assert_eq!(stmt.named_position(":v").unwrap(), 1);
        assert!(stmt.named_position("v").is_err());
        assert!(stmt.named_position("?1").is_err());

        stmt.bind_positional(1, Value::from_i64(7)).unwrap();
        assert_eq!(stmt.step(None).unwrap(), ZefirStatusCode::Row);
        assert_eq!(stmt.row_value(0).unwrap().as_int(), Some(7));
        assert_eq!(stmt.row_value(1).unwrap().as_int(), Some(7));
    }

    #[test]
    pub fn test_sparse_positional_index_uses_declared_slot() {
        let db = ZefirDatabase::new(ZefirDatabaseConfig {
            path: ":memory:".to_string(),
            experimental_features: None,
            async_io: false,
            encryption: None,
            vfs: IoBackend::Default,
            io: None,
            db_file: None,
            page_codec: None,
            open_flags: OpenFlags::default(),
        });
        let result = db.open().unwrap();
        assert!(!result.is_io());

        let conn = db.connect().unwrap();
        let mut stmt = conn.prepare_single("SELECT ?3").unwrap();

        assert_eq!(stmt.parameters_count(), 3);
        stmt.bind_positional(1, Value::from_i64(1)).unwrap();

        stmt.bind_positional(3, Value::from_i64(9)).unwrap();
        assert_eq!(stmt.step(None).unwrap(), ZefirStatusCode::Row);
        assert_eq!(stmt.row_value(0).unwrap().as_int(), Some(9));
    }

    #[test]
    pub fn test_sparse_positional_index_count_matches_sqlite() {
        let db = ZefirDatabase::new(ZefirDatabaseConfig {
            path: ":memory:".to_string(),
            experimental_features: None,
            async_io: false,
            encryption: None,
            vfs: IoBackend::Default,
            io: None,
            db_file: None,
            page_codec: None,
            open_flags: OpenFlags::default(),
        });
        let result = db.open().unwrap();
        assert!(!result.is_io());

        let conn = db.connect().unwrap();
        let mut stmt = conn.prepare_single("SELECT ?3").unwrap();

        assert_eq!(stmt.parameters_count(), 3);
        assert!(stmt.named_position("?1").is_err());
        assert_eq!(stmt.named_position("?3").unwrap(), 3);

        stmt.bind_positional(3, Value::from_i64(11)).unwrap();
        assert_eq!(stmt.step(None).unwrap(), ZefirStatusCode::Row);
        assert_eq!(stmt.row_value(0).unwrap().as_int(), Some(11));
    }

    #[test]
    pub fn test_insert_with_mixed_placeholders() {
        let db = ZefirDatabase::new(ZefirDatabaseConfig {
            path: ":memory:".to_string(),
            experimental_features: None,
            async_io: false,
            encryption: None,
            vfs: IoBackend::Default,
            io: None,
            db_file: None,
            page_codec: None,
            open_flags: OpenFlags::default(),
        });
        let result = db.open().unwrap();
        assert!(!result.is_io());

        let conn = db.connect().unwrap();
        let mut create_stmt = conn
            .prepare_single("CREATE TABLE users (name TEXT NOT NULL, age INTEGER NOT NULL)")
            .unwrap();
        assert_eq!(
            create_stmt.execute(None).unwrap().status,
            ZefirStatusCode::Done
        );

        let mut insert_stmt = conn
            .prepare_single("INSERT INTO users (name, age) VALUES (?, :age)")
            .unwrap();

        assert_eq!(insert_stmt.named_position("?1").unwrap(), 1);
        assert_eq!(insert_stmt.named_position(":age").unwrap(), 2);
        assert!(insert_stmt.named_position("age").is_err());

        insert_stmt
            .bind_positional(1, Value::build_text("alice"))
            .unwrap();
        let age_position = insert_stmt.named_position(":age").unwrap();
        insert_stmt
            .bind_positional(age_position, Value::from_i64(30))
            .unwrap();

        let insert_result = insert_stmt.execute(None).unwrap();
        assert_eq!(insert_result.status, ZefirStatusCode::Done);
        assert_eq!(insert_result.rows_changed, 1);

        let mut verify_stmt = conn
            .prepare_single("SELECT age FROM users WHERE name = 'alice'")
            .unwrap();
        assert_eq!(verify_stmt.step(None).unwrap(), ZefirStatusCode::Row);
        assert_eq!(verify_stmt.row_value(0).unwrap().as_int(), Some(30));
    }

    #[test]
    pub fn test_delete_with_mixed_placeholders() {
        let db = ZefirDatabase::new(ZefirDatabaseConfig {
            path: ":memory:".to_string(),
            experimental_features: None,
            async_io: false,
            encryption: None,
            vfs: IoBackend::Default,
            io: None,
            db_file: None,
            page_codec: None,
            open_flags: OpenFlags::default(),
        });
        let result = db.open().unwrap();
        assert!(!result.is_io());

        let conn = db.connect().unwrap();
        let mut create_stmt = conn
            .prepare_single("CREATE TABLE users (name TEXT NOT NULL, age INTEGER NOT NULL)")
            .unwrap();
        assert_eq!(
            create_stmt.execute(None).unwrap().status,
            ZefirStatusCode::Done
        );

        let mut seed_stmt = conn
            .prepare_single("INSERT INTO users (name, age) VALUES ('alice', 30), ('bob', 40)")
            .unwrap();
        assert_eq!(
            seed_stmt.execute(None).unwrap().status,
            ZefirStatusCode::Done
        );

        let mut delete_stmt = conn
            .prepare_single("DELETE FROM users WHERE name = ? AND age = :age")
            .unwrap();

        assert_eq!(delete_stmt.named_position("?1").unwrap(), 1);
        assert_eq!(delete_stmt.named_position(":age").unwrap(), 2);
        assert!(delete_stmt.named_position("age").is_err());

        delete_stmt
            .bind_positional(1, Value::build_text("alice"))
            .unwrap();
        let age_position = delete_stmt.named_position(":age").unwrap();
        delete_stmt
            .bind_positional(age_position, Value::from_i64(30))
            .unwrap();

        let delete_result = delete_stmt.execute(None).unwrap();
        assert_eq!(delete_result.status, ZefirStatusCode::Done);
        assert_eq!(delete_result.rows_changed, 1);

        let mut verify_stmt = conn.prepare_single("SELECT count(*) FROM users").unwrap();
        assert_eq!(verify_stmt.step(None).unwrap(), ZefirStatusCode::Row);
        assert_eq!(verify_stmt.row_value(0).unwrap().as_int(), Some(1));
    }

    #[cfg(feature = "encryption")]
    mod encryption_tests {
        use super::*;
        use tempfile::NamedTempFile;

        const TEST_CIPHER: &str = "aes256gcm";
        const TEST_HEXKEY: &str =
            "000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f";
        const WRONG_HEXKEY: &str =
            "ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff";

        fn create_encryption_opts() -> crate::rsapi::EncryptionOpts {
            crate::rsapi::EncryptionOpts {
                cipher: TEST_CIPHER.to_string(),
                hexkey: TEST_HEXKEY.to_string(),
            }
        }

        fn assert_integer(value: zefirdb_core::Value, expected: i64) {
            match value {
                zefirdb_core::Value::Numeric(zefirdb_core::Numeric::Integer(i)) => {
                    assert_eq!(i, expected)
                }
                _ => panic!("Expected integer {expected}, got {value:?}"),
            }
        }

        #[test]
        fn test_encryption() {
            let temp_file = NamedTempFile::new().unwrap();
            let db_path = temp_file.path().to_str().unwrap();

            // 1. Create encrypted database and insert data
            {
                let db = ZefirDatabase::new(ZefirDatabaseConfig {
                    path: db_path.to_string(),
                    experimental_features: Some("encryption".to_string()),
                    async_io: false,
                    encryption: Some(create_encryption_opts()),
                    vfs: IoBackend::Default,
                    io: None,
                    db_file: None,
                    page_codec: None,
                    open_flags: OpenFlags::default(),
                });
                let result = db.open().unwrap();
                assert!(!result.is_io());
                let conn = db.connect().unwrap();

                let mut stmt = conn
                    .prepare_single("CREATE TABLE test (id INTEGER PRIMARY KEY, value TEXT)")
                    .unwrap();
                stmt.execute(None).unwrap();

                let mut stmt = conn
                    .prepare_single("INSERT INTO test (id, value) VALUES (1, 'secret_data')")
                    .unwrap();
                stmt.execute(None).unwrap();

                // Checkpoint to ensure data is written to main db file
                let mut stmt = conn
                    .prepare_single("PRAGMA wal_checkpoint(TRUNCATE)")
                    .unwrap();
                stmt.execute(None).unwrap();
            }

            // 2. Verify data is encrypted on disk
            let content = std::fs::read(db_path).unwrap();
            assert!(content.len() > 1024);
            assert!(
                !content.windows(11).any(|w| w == b"secret_data"),
                "Plaintext should not appear in encrypted database file"
            );

            // 3. Reopen with correct key and verify data
            {
                let db = ZefirDatabase::new(ZefirDatabaseConfig {
                    path: db_path.to_string(),
                    experimental_features: Some("encryption".to_string()),
                    async_io: false,
                    encryption: Some(create_encryption_opts()),
                    vfs: IoBackend::Default,
                    io: None,
                    db_file: None,
                    page_codec: None,
                    open_flags: OpenFlags::default(),
                });
                let result = db.open().unwrap();
                assert!(!result.is_io());
                let conn = db.connect().unwrap();

                let mut stmt = conn
                    .prepare_single("SELECT id, value FROM test WHERE id = 1")
                    .unwrap();
                assert_eq!(stmt.step(None).unwrap(), ZefirStatusCode::Row);
                assert_integer(stmt.row_value(0).unwrap(), 1);
                assert_eq!(stmt.row_value(1).unwrap().to_text(), Some("secret_data"));
            }

            // 4. Verify opening with wrong key fails
            {
                let db = ZefirDatabase::new(ZefirDatabaseConfig {
                    path: db_path.to_string(),
                    experimental_features: Some("encryption".to_string()),
                    async_io: false,
                    encryption: Some(crate::rsapi::EncryptionOpts {
                        cipher: TEST_CIPHER.to_string(),
                        hexkey: WRONG_HEXKEY.to_string(),
                    }),
                    vfs: IoBackend::Default,
                    io: None,
                    db_file: None,
                    page_codec: None,
                    open_flags: OpenFlags::default(),
                });
                assert!(db.open().is_err(), "Opening with wrong key should fail");
            }

            // 5. Verify opening without encryption fails
            {
                let db = ZefirDatabase::new(ZefirDatabaseConfig {
                    path: db_path.to_string(),
                    experimental_features: Some("encryption".to_string()),
                    async_io: false,
                    encryption: None,
                    vfs: IoBackend::Default,
                    io: None,
                    db_file: None,
                    page_codec: None,
                    open_flags: OpenFlags::default(),
                });
                let result = db.open();
                println!("result: {result:?}");
                assert!(
                    result.is_err(),
                    "Opening encrypted database without key should fail"
                );
            }
        }
    }

    /// Reproducer: stale DATABASE_MANAGER entry when old ZefirDatabase/ZefirConnection
    /// haven't been GC'd (dropped) before reopening at the same path.
    ///
    /// Steps (mirrors the React Native bug report):
    ///   1. Open database A via SDK, create table "cache", close connection
    ///   2. Copy A.db → B.db, delete A.db
    ///   3. Open a *new* database at path A.db — while old db_a/conn_a still alive
    ///   4. CREATE TABLE cache should succeed (A.db is fresh) but fails with
    ///      "table cache already exists" because the registry returned the stale Database
    #[test]
    pub fn test_stale_registry_with_live_sdk_handles() {
        let tmp_dir = tempfile::TempDir::new().unwrap();
        let path_a = tmp_dir.path().join("A.db");
        let path_b = tmp_dir.path().join("B.db");

        // 1. Open database A via SDK and create a table.
        let db_a = ZefirDatabase::new(ZefirDatabaseConfig {
            path: path_a.to_str().unwrap().to_string(),
            experimental_features: None,
            async_io: false,
            encryption: None,
            vfs: IoBackend::Default,
            io: None,
            db_file: None,
            page_codec: None,
            open_flags: OpenFlags::default(),
        });
        let _ = db_a.open().unwrap();
        let conn_a = db_a.connect().unwrap();

        let mut stmt = conn_a
            .prepare_single("CREATE TABLE cache(x INTEGER)")
            .unwrap();
        assert_eq!(stmt.execute(None).unwrap().status, ZefirStatusCode::Done);
        drop(stmt);

        // Close the connection but do NOT drop conn_a or db_a — simulates
        // the JS GC not having collected them yet.
        conn_a.close().unwrap();

        // 2. Copy A.db → B.db, then delete A.db (and WAL/SHM files).
        std::fs::copy(&path_a, &path_b).unwrap();
        std::fs::remove_file(&path_a).unwrap();
        for ext in &["-wal", "-shm"] {
            let src = tmp_dir.path().join(format!("A.db{ext}"));
            let dst = tmp_dir.path().join(format!("B.db{ext}"));
            if src.exists() {
                std::fs::copy(&src, &dst).unwrap();
                std::fs::remove_file(&src).unwrap();
            }
        }

        // 3. Open a new database at the same path A.db.
        //    The old db_a and conn_a are still alive — this is the key difference
        //    from test_sdk_close_finalizes_leaked_statements which drops everything.
        let db_a2 = ZefirDatabase::new(ZefirDatabaseConfig {
            path: path_a.to_str().unwrap().to_string(),
            experimental_features: None,
            async_io: false,
            encryption: None,
            vfs: IoBackend::Default,
            io: None,
            db_file: None,
            page_codec: None,
            open_flags: OpenFlags::default(),
        });
        let _ = db_a2.open().unwrap();
        let conn_a2 = db_a2.connect().unwrap();

        // 4. A.db should be a fresh empty database — CREATE TABLE cache must succeed.
        let mut stmt2 = conn_a2
            .prepare_single("CREATE TABLE cache(x INTEGER)")
            .expect("prepare should succeed on fresh database");
        let result = stmt2.execute(None);
        assert_eq!(
            result.unwrap().status,
            ZefirStatusCode::Done,
            "CREATE TABLE cache on a fresh A.db should succeed — \
             stale DATABASE_MANAGER entry returned the old Database"
        );

        // Cleanup: drop old handles (simulates eventual GC).
        drop(conn_a);
        drop(db_a);
    }

    /// Regression test: connection.close() must finalize all outstanding statements
    /// to break the Statement → Arc<Connection> → Arc<Database> chain that keeps the
    /// database alive in DATABASE_MANAGER after a file rename.
    #[test]
    pub fn test_close_finalizes_outstanding_statements() {
        let db = ZefirDatabase::new(ZefirDatabaseConfig {
            path: ":memory:".to_string(),
            experimental_features: None,
            async_io: false,
            encryption: None,
            vfs: IoBackend::Default,
            io: None,
            db_file: None,
            page_codec: None,
            open_flags: OpenFlags::default(),
        });
        let result = db.open().unwrap();
        assert!(!result.is_io());

        let conn = db.connect().unwrap();

        // Create a statement but do NOT finalize or drop it
        let mut stmt = conn.prepare_single("SELECT 1").unwrap();
        assert_eq!(stmt.step(None).unwrap(), ZefirStatusCode::Row);

        // close() should finalize the outstanding statement
        conn.close().unwrap();

        // The statement should now be finalized — using it returns an error
        let result = stmt.step(None);
        assert!(result.is_err());
        match result.unwrap_err() {
            ZefirDBError::Misuse(msg) => assert_eq!(msg, FINALIZED_ERR),
            other => panic!("expected Misuse error, got: {other:?}"),
        }
    }

    /// Test that finalize() sets the statement handle to None, making subsequent
    /// operations return "statement has been finalized".
    #[test]
    pub fn test_finalize_disposes_statement() {
        let db = ZefirDatabase::new(ZefirDatabaseConfig {
            path: ":memory:".to_string(),
            experimental_features: None,
            async_io: false,
            encryption: None,
            vfs: IoBackend::Default,
            io: None,
            db_file: None,
            page_codec: None,
            open_flags: OpenFlags::default(),
        });
        let result = db.open().unwrap();
        assert!(!result.is_io());

        let conn = db.connect().unwrap();
        let mut stmt = conn.prepare_single("SELECT 1").unwrap();

        // Finalize the statement
        assert_eq!(stmt.finalize(None).unwrap(), ZefirStatusCode::Done);

        // All operations should now return "statement has been finalized"
        assert!(stmt.step(None).is_err());
        assert!(stmt.execute(None).is_err());
        assert!(stmt.reset().is_err());
        assert!(stmt.run_io().is_err());
        assert!(stmt.bind_positional(1, Value::Null).is_err());
        assert_eq!(stmt.n_change(), 0);
        assert_eq!(stmt.column_count(), 0);
        assert_eq!(stmt.parameters_count(), 0);
    }

    /// Opens a file database with two connections. The second one gives up on locks after 1ms.
    fn open_holder_and_writer() -> (
        tempfile::NamedTempFile,
        Arc<super::ZefirConnection>,
        Arc<super::ZefirConnection>,
    ) {
        let temp_file = tempfile::NamedTempFile::new().unwrap();
        let mut config = config_with_features(None);
        config.path = temp_file.path().to_str().unwrap().to_string();
        let db = ZefirDatabase::new(config);
        let _ = db.open().unwrap();
        let holder = db.connect().unwrap();
        let writer = db.connect().unwrap();
        writer.set_busy_timeout(std::time::Duration::from_millis(1));
        (temp_file, holder, writer)
    }

    fn execute_sql(conn: &Arc<super::ZefirConnection>, sql: &str) {
        let mut stmt = conn.prepare_single(sql).unwrap();
        assert_eq!(stmt.execute(None).unwrap().status, ZefirStatusCode::Done);
    }

    fn count_rows(conn: &Arc<super::ZefirConnection>) -> Value {
        let mut count = conn.prepare_single("SELECT count(*) FROM t").unwrap();
        assert_eq!(count.step(None).unwrap(), ZefirStatusCode::Row);
        count.row_value(0).unwrap()
    }

    #[test]
    fn finalize_does_not_resume_statements_that_failed_with_busy() {
        let (_file, holder, writer) = open_holder_and_writer();
        execute_sql(&holder, "CREATE TABLE t(x INTEGER)");
        execute_sql(&holder, "BEGIN IMMEDIATE");

        let mut failed = Vec::new();
        for sql in ["INSERT INTO t VALUES (1)", "BEGIN IMMEDIATE"] {
            let mut stmt = writer.prepare_single(sql).unwrap();
            let result = stmt.execute(None);
            assert!(
                matches!(result, Err(ZefirDBError::Busy(_))),
                "{sql}: {result:?}"
            );
            failed.push(stmt);
        }

        execute_sql(&holder, "ROLLBACK");
        for mut stmt in failed {
            assert_eq!(stmt.finalize(None).unwrap(), ZefirStatusCode::Done);
        }

        assert!(
            writer.get_auto_commit(),
            "finalize opened the transaction of a BEGIN IMMEDIATE that returned Busy"
        );
        assert_eq!(
            count_rows(&holder),
            Value::from_i64(0),
            "finalize committed an INSERT whose execute returned Busy"
        );
    }

    #[test]
    fn finalize_commits_insert_returning_after_a_partial_read() {
        let (_file, holder, writer) = open_holder_and_writer();
        execute_sql(&holder, "CREATE TABLE t(x INTEGER)");

        let mut insert = writer
            .prepare_single("INSERT INTO t VALUES (1), (2), (3) RETURNING x")
            .unwrap();
        assert_eq!(insert.step(None).unwrap(), ZefirStatusCode::Row);
        assert_eq!(insert.finalize(None).unwrap(), ZefirStatusCode::Done);

        assert_eq!(count_rows(&holder), Value::from_i64(3));
        assert!(writer.get_auto_commit());
    }

    // A sync operation that needs the write lock waits for the connection holding it, so that
    // connection must be able to finish its transaction while the sync operation is active.
    #[test]
    fn sync_operation_lets_the_write_lock_holder_finish_its_transaction() {
        let (_file, holder, other) = open_holder_and_writer();
        execute_sql(&holder, "CREATE TABLE t(x INTEGER)");
        let gate = Arc::new(super::SyncBusyGate::default());
        let config = config_with_features(None);
        let holder = super::ZefirConnection::new_with_sync_busy(
            &config,
            holder.connection.clone(),
            Some(gate.clone()),
        );
        let other = super::ZefirConnection::new_with_sync_busy(
            &config,
            other.connection.clone(),
            Some(gate.clone()),
        );

        for (end, rows_in_transaction) in [("COMMIT", 2), ("ROLLBACK", 4)] {
            execute_sql(&holder, "BEGIN IMMEDIATE");
            let mut prepared_before_sync =
                holder.prepare_single("INSERT INTO t VALUES (1)").unwrap();
            let _sync = super::SyncBusyGuard::new(gate.clone());

            let result = other.prepare_single("SELECT count(*) FROM t");
            assert!(matches!(result, Err(ZefirDBError::Busy(_))), "{end}");

            assert_eq!(
                prepared_before_sync.execute(None).unwrap().status,
                ZefirStatusCode::Done
            );
            execute_sql(&holder, "INSERT INTO t VALUES (2)");
            assert_eq!(
                count_rows(&holder),
                Value::from_i64(rows_in_transaction),
                "{end}"
            );
            execute_sql(&holder, end);

            let result = holder.prepare_single("SELECT count(*) FROM t");
            assert!(matches!(result, Err(ZefirDBError::Busy(_))), "{end}");
        }
        assert_eq!(count_rows(&other), Value::from_i64(2));
    }
}
