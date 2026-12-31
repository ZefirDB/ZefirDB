export class SqliteError extends Error {
    name;
    code;
    rawCode;
    /** For errors raised by `batch()`: the zero-based index of the failing
     * statement. */
    batchIndex;
    /** For errors raised by `batch()`: one entry per input statement, in
     * order — the completed statement's `ResultSet`, or `null` for the
     * failing statement and the statements that did not run. In a
     * non-atomic batch the completed statements' effects are committed; in
     * an atomic batch they were rolled back unless `rollbackError` is set.
     * Empty when the batch failed client-side before anything was sent. */
    batchResults;
    /** A rollback error that occurred while handling this error. */
    rollbackError;
    constructor(message, code, rawCode) {
        super(message);
        this.name = 'SqliteError';
        this.code = code;
        this.rawCode = rawCode;
        Error.captureStackTrace(this, SqliteError);
    }
}
/** Prepares SQL on a native database and throws its errors as `SqliteError`. */
export function prepareStatement(db, sql) {
    try {
        return db.prepare(sql);
    }
    catch (err) {
        throw convertError(err);
    }
}
/** Steps a native statement or executor and throws its errors as `SqliteError`. */
export function stepSync(stmt) {
    try {
        return stmt.stepSync();
    }
    catch (err) {
        throw convertError(err);
    }
}
/** Resets a native statement and throws its errors as `SqliteError`. */
export function resetStatement(stmt) {
    try {
        stmt.reset();
    }
    catch (err) {
        throw convertError(err);
    }
}
/** Runs the native I/O loop once and throws its errors as `SqliteError`. */
export function ioLoopSync(db) {
    try {
        db.ioLoopSync();
    }
    catch (err) {
        throw convertError(err);
    }
}
const convertibleErrorTypes = { TypeError };
const CONVERTIBLE_ERROR_PREFIX = "[ZEFIRDB_CONVERT_TYPE]";
export function convertError(err) {
    if ((err.code ?? "").startsWith(CONVERTIBLE_ERROR_PREFIX)) {
        return createErrorByName(err.code.substring(CONVERTIBLE_ERROR_PREFIX.length), err.message);
    }
    return new SqliteError(err.message, err.code, err.rawCode);
}
function createErrorByName(name, message) {
    const ErrorConstructor = convertibleErrorTypes[name];
    if (!ErrorConstructor) {
        throw new Error(`unknown error type ${name} from ZefirDB`);
    }
    return new ErrorConstructor(message);
}
