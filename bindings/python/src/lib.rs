mod zefirdb;

// TODO: audit thread-safety of wrapped types and Python::attach() usage before removing gil_used
#[pyo3::pymodule(gil_used = true)]
mod _zefirdb {
    #[allow(non_upper_case_globals)]
    #[pymodule_export]
    const __version__: &str = zefirdb_sdk_kit::rsapi::ZefirDatabase::version();

    // database exports
    #[pymodule_export]
    use crate::zefirdb::{
        py_zefirdb_database_open, py_zefirdb_setup, PyZefirConnection, PyZefirDatabase,
        PyZefirDatabaseConfig, PyZefirEncryptionConfig, PyZefirExecutionResult, PyZefirLog,
        PyZefirSetupConfig, PyZefirStatement, PyZefirStatusCode,
    };

    // exception exports
    #[pymodule_export]
    use crate::zefirdb::{
        Busy, BusySnapshot, Constraint, Corrupt, DatabaseFull, Error, Interrupt, IoError, Mismatch,
        Misuse, NotAdb, Readonly,
    };
}
