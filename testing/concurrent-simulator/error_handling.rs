//! Shared error classification for whopper's in-process and multi-
//! process drivers. Both drivers respond identically to the engine's
//! retryable/non-retryable error contract; centralising the rules
//! here keeps the two paths from drifting when a new error class is
//! added.

use zefirdb_core::ZefirError;

/// What the simulator driver should do when an operation returns an
/// error. Computed by `classify_op_error`; the actual state mutation
/// (queuing an operation, resetting txn id, respawning a worker
/// process, propagating the error) lives in each driver because the
/// state shape differs (per-fiber struct in-process vs.
/// per-connection slot multiprocess).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ErrorAction {
    /// Queue `Operation::Rollback` so the outer transaction is
    /// closed cleanly before the next workload pick.
    Rollback,
    /// Drop the per-fiber transaction id; the engine has already
    /// returned to autocommit on its side.
    ClearTxn,
    /// The worker is in an unrecoverable state — respawn its
    /// process. Multiprocess only; in-process drivers map this to
    /// `Fatal`.
    Respawn,
    /// Propagate the error and abort the simulation step.
    Fatal,
}

fn recoverable_error_action(in_tx: bool) -> ErrorAction {
    if in_tx {
        ErrorAction::Rollback
    } else {
        ErrorAction::ClearTxn
    }
}

/// Classify a `ZefirError` returned by a simulator op.
///
/// `in_tx` should be true iff the fiber is mid an explicit
/// transaction that needs rolling back (i.e. not autocommit). The
/// drivers compute this from their own fiber-state tracking before
/// calling in.
pub(crate) fn classify_op_error(err: &ZefirError, in_tx: bool) -> ErrorAction {
    // A non-cycling sequence reaching its max/min value is expected: the
    // workload generator easily triggers it with tight bounds (e.g.
    // start=1, increment=5, max=36 → only 8 values exist). DatabaseFull
    // (pager out of pages, autoincrement rowid overflow) stays fatal.
    match err {
        ZefirError::SchemaUpdated
        | ZefirError::SchemaConflict
        | ZefirError::TableLocked
        | ZefirError::Busy
        | ZefirError::BusySnapshot
        | ZefirError::WriteWriteConflict
        | ZefirError::CommitDependencyAborted
        | ZefirError::InvalidArgument(..)
        | ZefirError::UndefinedIndex { .. }
        | ZefirError::UndefinedDatabase { .. }
        | ZefirError::DependentObjects(..)
        | ZefirError::UndefinedObject { .. }
        | ZefirError::WrongObjectType(_)
        | ZefirError::TxError(..)
        | ZefirError::UndefinedSavepoint { .. }
        | ZefirError::TransactionAlreadyActive
        | ZefirError::NoActiveTransaction { .. }
        | ZefirError::OutOfMemory => recoverable_error_action(in_tx),
        ZefirError::SequenceExhausted(_) => recoverable_error_action(in_tx),
        // `SimulatorIO` injects these on purpose. The statement must fail cleanly, and the
        // properties check that the database stays correct.
        err if crate::io::is_injected_io_error(err) => recoverable_error_action(in_tx),
        err if err.is_parse_error() => recoverable_error_action(in_tx),
        ZefirError::Corrupt(_) | ZefirError::CheckpointFailed(_) => ErrorAction::Respawn,
        _ => ErrorAction::Fatal,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_error_in_tx_queues_rollback() {
        let err = ZefirError::ParseError("nope".into());
        assert_eq!(classify_op_error(&err, true), ErrorAction::Rollback);
    }

    #[test]
    fn refused_drop_of_an_object_with_dependents_is_recoverable() {
        let err = ZefirError::dependent_objects(
            "sequence s".into(),
            vec!["the default of column c in table t depends on sequence s".into()],
        );
        assert_eq!(classify_op_error(&err, true), ErrorAction::Rollback);
        assert_eq!(classify_op_error(&err, false), ErrorAction::ClearTxn);
    }

    #[test]
    fn parse_error_autocommit_clears_txn() {
        let err = ZefirError::ParseError("nope".into());
        assert_eq!(classify_op_error(&err, false), ErrorAction::ClearTxn);
    }

    #[test]
    fn sequence_exhaustion_is_swallowed() {
        let err = ZefirError::sequence_exhausted("s".into(), false, i64::MIN);
        assert_eq!(classify_op_error(&err, true), ErrorAction::Rollback);
        assert_eq!(classify_op_error(&err, false), ErrorAction::ClearTxn);
    }

    #[test]
    fn generic_database_full_is_fatal() {
        let err = ZefirError::DatabaseFull;
        assert_eq!(classify_op_error(&err, true), ErrorAction::Fatal);
        assert_eq!(classify_op_error(&err, false), ErrorAction::Fatal);
    }

    #[test]
    fn out_of_memory_is_recoverable() {
        assert_eq!(
            classify_op_error(&ZefirError::OutOfMemory, true),
            ErrorAction::Rollback
        );
        assert_eq!(
            classify_op_error(&ZefirError::OutOfMemory, false),
            ErrorAction::ClearTxn
        );
    }

    #[test]
    fn corrupt_respawns() {
        let err = ZefirError::Corrupt("bad page".into());
        assert_eq!(classify_op_error(&err, true), ErrorAction::Respawn);
    }

    #[test]
    fn unknown_error_is_fatal() {
        let err = ZefirError::InternalError("unexpected".into());
        assert_eq!(classify_op_error(&err, true), ErrorAction::Fatal);
    }
}
