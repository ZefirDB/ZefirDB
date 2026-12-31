import { NativeDatabase, NativeExecutor, NativeStatement, StepResult } from "./types.js";
export declare class SqliteError extends Error {
    name: string;
    code: string;
    rawCode: string;
    /** For errors raised by `batch()`: the zero-based index of the failing
     * statement. */
    batchIndex?: number;
    /** For errors raised by `batch()`: one entry per input statement, in
     * order — the completed statement's `ResultSet`, or `null` for the
     * failing statement and the statements that did not run. In a
     * non-atomic batch the completed statements' effects are committed; in
     * an atomic batch they were rolled back unless `rollbackError` is set.
     * Empty when the batch failed client-side before anything was sent. */
    batchResults?: Array<any | null>;
    /** A rollback error that occurred while handling this error. */
    rollbackError?: Error;
    constructor(message: any, code: any, rawCode: any);
}
/** Prepares SQL on a native database and throws its errors as `SqliteError`. */
export declare function prepareStatement(db: NativeDatabase, sql: string): NativeStatement;
/** Steps a native statement or executor and throws its errors as `SqliteError`. */
export declare function stepSync(stmt: NativeStatement | NativeExecutor): StepResult;
/** Resets a native statement and throws its errors as `SqliteError`. */
export declare function resetStatement(stmt: NativeStatement): void;
/** Runs the native I/O loop once and throws its errors as `SqliteError`. */
export declare function ioLoopSync(db: NativeDatabase): void;
export declare function convertError(err: any): any;
//# sourceMappingURL=sqlite-error.d.ts.map