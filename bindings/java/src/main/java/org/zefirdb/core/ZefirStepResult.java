package org.zefirdb.core;

import java.util.Arrays;
import org.zefirdb.annotations.NativeInvocation;
import org.zefirdb.annotations.Nullable;

/** Represents the step result of zefirdb's statement's step function. */
public final class ZefirStepResult {

  private static final int STEP_RESULT_ID_ROW = 10;
  private static final int STEP_RESULT_ID_IO = 20;
  private static final int STEP_RESULT_ID_DONE = 30;
  private static final int STEP_RESULT_ID_INTERRUPT = 40;
  // Indicates that the database file could not be written because of concurrent activity by some
  // other connection
  private static final int STEP_RESULT_ID_BUSY = 50;
  private static final int STEP_RESULT_ID_ERROR = 60;

  // Identifier for ZefirDB's StepResult
  private final int stepResultId;

  @Nullable private final Object[] result;

  @Nullable private final String errorMessage;

  @NativeInvocation(invokedFrom = "zefirdb_statement.rs")
  public ZefirStepResult(int stepResultId) {
    this.stepResultId = stepResultId;
    this.result = null;
    this.errorMessage = null;
  }

  @NativeInvocation(invokedFrom = "zefirdb_statement.rs")
  public ZefirStepResult(int stepResultId, Object[] result) {
    this.stepResultId = stepResultId;
    this.result = result;
    this.errorMessage = null;
  }

  @NativeInvocation(invokedFrom = "zefirdb_statement.rs")
  public ZefirStepResult(int stepResultId, String errorMessage) {
    this.stepResultId = stepResultId;
    this.result = null;
    this.errorMessage = errorMessage;
  }

  public boolean isRow() {
    return stepResultId == STEP_RESULT_ID_ROW;
  }

  public boolean isDone() {
    return stepResultId == STEP_RESULT_ID_DONE;
  }

  public boolean isInInvalidState() {
    // current implementation doesn't allow STEP_RESULT_ID_IO to be returned
    return (stepResultId == STEP_RESULT_ID_IO
        || stepResultId == STEP_RESULT_ID_INTERRUPT
        || stepResultId == STEP_RESULT_ID_BUSY
        || stepResultId == STEP_RESULT_ID_ERROR);
  }

  @Nullable
  public Object[] getResult() {
    return result;
  }

  @Nullable
  public String getErrorMessage() {
    return errorMessage;
  }

  @Override
  public String toString() {
    return ("zefirdbStepResult{"
        + "stepResultName="
        + getStepResultName()
        + ", result="
        + Arrays.toString(result)
        + '}');
  }

  private String getStepResultName() {
    switch (stepResultId) {
      case STEP_RESULT_ID_ROW:
        return "ROW";
      case STEP_RESULT_ID_IO:
        return "IO";
      case STEP_RESULT_ID_DONE:
        return "DONE";
      case STEP_RESULT_ID_INTERRUPT:
        return "INTERRUPT";
      case STEP_RESULT_ID_BUSY:
        return "BUSY";
      case STEP_RESULT_ID_ERROR:
        return "ERROR";
      default:
        return "UNKNOWN";
    }
  }
}
