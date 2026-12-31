//! JSON-line protocol for coordinator-worker communication in multiprocess mode.

use serde::{Deserialize, Serialize};
use zefirdb_core::{Value, ZefirError};

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WorkerCoordinationOpenMode {
    Exclusive,
    MultiProcess,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkerStartupTelemetry {
    pub loaded_from_disk_scan: bool,
    pub(crate) reopened_max_frame: u64,
    pub reopened_nbackfills: u64,
    pub reopened_checkpoint_seq: u32,
    pub(crate) coordination_open_mode: Option<WorkerCoordinationOpenMode>,
    pub(crate) sanitized_backfill_proof_on_open: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkerSharedWalSnapshot {
    pub max_frame: u64,
    pub nbackfills: u64,
    pub checkpoint_seq: u32,
    pub(crate) frame_index_overflowed: bool,
}

/// Command sent from coordinator to worker over stdin.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub(crate) enum WorkerCommand {
    /// Execute a SQL statement and return the result.
    Execute { connection_idx: usize, sql: String },
    /// Disable connection-level automatic checkpointing.
    DisableAutoCheckpoint { connection_idx: usize },
    /// Run a bounded passive checkpoint directly through the pager.
    PassiveCheckpoint {
        connection_idx: usize,
        upper_bound_inclusive: Option<u64>,
    },
    /// Clear the durable backfill proof without disturbing the authority snapshot.
    ClearBackfillProof,
    /// Install a valid durable proof while keeping published nbackfills at zero.
    InstallUnpublishedBackfillProof {
        connection_idx: usize,
        upper_bound_inclusive: u64,
    },
    /// Read the authoritative shared WAL snapshot for deterministic assertions.
    ReadSharedWalSnapshot,
    /// Read the authoritative shared wal-index mapping for one page.
    FindFrameForPage { page_id: u64 },
    /// Gracefully shut down the worker.
    Shutdown,
}

/// Response sent from worker to coordinator over stdout.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub(crate) enum WorkerResponse {
    /// Worker has initialized and is ready to accept commands.
    Ready {
        telemetry: WorkerStartupTelemetry,
    },
    /// A non-query control command succeeded.
    Ack,
    /// Shared WAL snapshot read for deterministic restart assertions.
    SharedWalSnapshot {
        snapshot: Option<WorkerSharedWalSnapshot>,
    },
    FrameLookup {
        frame_id: Option<u64>,
    },
    /// SQL execution succeeded, returning rows.
    Ok {
        rows: Vec<Vec<Value>>,
    },
    /// SQL execution failed with an error.
    Error {
        error_kind: String,
        message: String,
    },
}

impl WorkerResponse {
    /// Convert this response into an `OpResult` for the property system.
    pub(crate) fn into_op_result(self) -> Result<Vec<Vec<Value>>, ZefirError> {
        match self {
            WorkerResponse::Ok { rows } => Ok(rows),
            WorkerResponse::Error {
                error_kind,
                message,
            } => Err(error_kind_to_zefir_error(&error_kind, &message)),
            WorkerResponse::Ready { .. }
            | WorkerResponse::Ack
            | WorkerResponse::SharedWalSnapshot { .. }
            | WorkerResponse::FrameLookup { .. } => Err(ZefirError::InternalError(
                "worker returned a non-SQL response to SQL execution".into(),
            )),
        }
    }
}

/// Extract the wire payload for a `ZefirError`'s message field. For
/// variants that carry an inner `String`, return that string directly
/// (so it round-trips through `error_kind_to_zefir_error` unchanged).
/// For unit variants, return the Display form. Using `Display` for
/// inner-string variants would prepend the Display prefix
/// (e.g. `"Corrupt database: {0}"`); the receiver would then
/// reconstruct `ZefirError::Corrupt("Corrupt database: ...")`. A
/// `SequenceExhausted` sends its sequence name and its limit, on two lines;
/// the direction rides in the error kind. `DependentObjects` sends what was dropped and then each
/// dependent object, one per line.
pub(crate) fn zefir_error_to_message(err: &ZefirError) -> String {
    match err {
        ZefirError::SequenceExhausted(exhausted) => {
            format!("{}\n{}", exhausted.name, exhausted.limit)
        }
        ZefirError::DependentObjects(refusal) => std::iter::once(&refusal.dropped)
            .chain(&refusal.dependents)
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join("\n"),
        ZefirError::Corrupt(s)
        | ZefirError::InternalError(s)
        | ZefirError::ParseError(s)
        | ZefirError::TxError(s)
        | ZefirError::InvalidArgument(s)
        | ZefirError::Constraint(s)
        | ZefirError::Conflict(s)
        | ZefirError::CheckpointFailed(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Classify a `ZefirError` into an error_kind string for the protocol.
pub(crate) fn zefir_error_to_kind(err: &ZefirError) -> &'static str {
    match err {
        ZefirError::Busy => "Busy",
        ZefirError::BusySnapshot => "BusySnapshot",
        ZefirError::WriteWriteConflict => "WriteWriteConflict",
        ZefirError::CommitDependencyAborted => "CommitDependencyAborted",
        ZefirError::SchemaUpdated => "SchemaUpdated",
        ZefirError::SchemaConflict => "SchemaConflict",
        ZefirError::TableLocked => "TableLocked",
        ZefirError::InvalidArgument(_)
        | ZefirError::UndefinedIndex { .. }
        | ZefirError::UndefinedDatabase { .. } => "InvalidArgument",
        ZefirError::Constraint(_) => "Constraint",
        ZefirError::Corrupt(_) => "Corrupt",
        ZefirError::ReadOnly => "ReadOnly",
        ZefirError::Interrupt => "Interrupt",
        ZefirError::InternalError(_) => "InternalError",
        ZefirError::Conflict(_) => "Conflict",
        ZefirError::CheckpointFailed(_) => "CheckpointFailed",
        err if err.is_parse_error() => "ParseError",
        ZefirError::DependentObjects(_) => "DependentObjects",
        ZefirError::TxError(_) | ZefirError::UndefinedSavepoint { .. } => "TxError",
        ZefirError::TransactionAlreadyActive => "TransactionAlreadyActive",
        ZefirError::NoActiveTransaction { op: "commit" } => "NoActiveTransactionCommit",
        ZefirError::NoActiveTransaction { .. } => "NoActiveTransactionRollback",
        ZefirError::DatabaseFull => "DatabaseFull",
        ZefirError::SequenceExhausted(exhausted) if exhausted.ascending => "SequenceExhaustedMax",
        ZefirError::SequenceExhausted(_) => "SequenceExhaustedMin",
        ZefirError::OutOfMemory => "OutOfMemory",
        _ => "Other",
    }
}

/// Map an error_kind string back to a `ZefirError`.
fn error_kind_to_zefir_error(kind: &str, message: &str) -> ZefirError {
    match kind {
        "Busy" => ZefirError::Busy,
        "BusySnapshot" => ZefirError::BusySnapshot,
        "WriteWriteConflict" => ZefirError::WriteWriteConflict,
        "CommitDependencyAborted" => ZefirError::CommitDependencyAborted,
        "SchemaUpdated" => ZefirError::SchemaUpdated,
        "SchemaConflict" => ZefirError::SchemaConflict,
        "TableLocked" => ZefirError::TableLocked,
        "InvalidArgument" => ZefirError::InvalidArgument(message.to_string()),
        "Constraint" => ZefirError::Constraint(message.to_string()),
        "Corrupt" => ZefirError::Corrupt(message.to_string()),
        "ReadOnly" => ZefirError::ReadOnly,
        "Interrupt" => ZefirError::Interrupt,
        "InternalError" => ZefirError::InternalError(message.to_string()),
        "Conflict" => ZefirError::Conflict(message.to_string()),
        "CheckpointFailed" => ZefirError::CheckpointFailed(message.to_string()),
        "ParseError" => ZefirError::ParseError(message.to_string()),
        "DependentObjects" => {
            let mut lines = message.lines().map(str::to_string);
            let dropped = lines.next().unwrap_or_default();
            ZefirError::dependent_objects(dropped, lines.collect())
        }
        "TxError" => ZefirError::TxError(message.to_string()),
        "TransactionAlreadyActive" => ZefirError::TransactionAlreadyActive,
        "NoActiveTransactionCommit" => ZefirError::NoActiveTransaction { op: "commit" },
        "NoActiveTransactionRollback" => ZefirError::NoActiveTransaction { op: "rollback" },
        "DatabaseFull" => ZefirError::DatabaseFull,
        "SequenceExhaustedMax" | "SequenceExhaustedMin" => {
            let (name, limit) = message.rsplit_once('\n').unwrap_or((message, "0"));
            ZefirError::sequence_exhausted(
                name.to_string(),
                kind == "SequenceExhaustedMax",
                limit.parse().unwrap_or_default(),
            )
        }
        "OutOfMemory" => ZefirError::OutOfMemory,
        _ => ZefirError::InternalError(format!("{kind}: {message}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protocol_round_trips_a_refused_drop_with_its_dependent_objects() {
        let sent = ZefirError::dependent_objects(
            "table t".into(),
            vec![
                "view v depends on table t".into(),
                "view w depends on view v".into(),
            ],
        );
        let received =
            error_kind_to_zefir_error(zefir_error_to_kind(&sent), &zefir_error_to_message(&sent));
        assert_eq!(received.to_string(), sent.to_string());
        assert!(matches!(received, ZefirError::DependentObjects(_)));
    }

    /// Every `ZefirError` variant the multiprocess handler relies on for
    /// classification must round-trip through `zefir_error_to_kind` +
    /// `error_kind_to_zefir_error` without collapsing into a different
    /// variant. The historical failure mode: ParseError (and TxError, and
    /// DatabaseFull) fell through to the `_ => "Other"` arm and the
    /// receiving side reconstructed them as `InternalError`, masking the
    /// classification from the multiprocess error handler — which then
    /// fatal'd on any benign ParseError such as the workload-generated
    /// `currval` on an undefined sequence.
    #[test]
    fn protocol_round_trips_classification_relevant_variants() {
        type RoundTripCase = (ZefirError, fn(&ZefirError) -> bool);
        let cases: &[RoundTripCase] = &[
            (
                ZefirError::ParseError("x".into()),
                |e| matches!(e, ZefirError::ParseError(m) if m == "x"),
            ),
            (
                ZefirError::TxError("y".into()),
                |e| matches!(e, ZefirError::TxError(m) if m == "y"),
            ),
            (ZefirError::sequence_exhausted("s".into(), false, -5), |e| {
                matches!(e, ZefirError::SequenceExhausted(exhausted)
                        if exhausted.name == "s" && !exhausted.ascending && exhausted.limit == -5)
            }),
            (ZefirError::DatabaseFull, |e| {
                matches!(e, ZefirError::DatabaseFull)
            }),
            (ZefirError::Busy, |e| matches!(e, ZefirError::Busy)),
            (ZefirError::OutOfMemory, |e| {
                matches!(e, ZefirError::OutOfMemory)
            }),
            (ZefirError::WriteWriteConflict, |e| {
                matches!(e, ZefirError::WriteWriteConflict)
            }),
            (
                ZefirError::Corrupt("c".into()),
                |e| matches!(e, ZefirError::Corrupt(m) if m == "c"),
            ),
        ];
        for (orig, predicate) in cases {
            let kind = zefir_error_to_kind(orig);
            let msg = match orig {
                ZefirError::ParseError(s) | ZefirError::TxError(s) | ZefirError::Corrupt(s) => {
                    s.clone()
                }
                ZefirError::SequenceExhausted(exhausted) => {
                    format!("{}\n{}", exhausted.name, exhausted.limit)
                }
                _ => String::new(),
            };
            let reconstructed = error_kind_to_zefir_error(kind, &msg);
            assert!(
                predicate(&reconstructed),
                "{orig:?} did not round-trip; got kind={kind:?}, reconstructed={reconstructed:?}",
            );
        }
    }
}
