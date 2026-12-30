package org.zefirdb.exceptions;

import java.sql.SQLException;
import org.zefirdb.ZefirDBErrorCode;

public final class ZefirException extends SQLException {

  private ZefirDBErrorCode resultCode;

  public ZefirException(String message, ZefirDBErrorCode resultCode) {
    super(message, null, resultCode.code & 0xff);
    this.resultCode = resultCode;
  }

  public ZefirDBErrorCode getResultCode() {
    return resultCode;
  }
}
