package org.zefirdb.utils;

import static org.zefirdb.utils.ByteArrayUtils.utf8ByteBufferToString;

import java.sql.SQLException;
import org.zefirdb.ZefirDBErrorCode;
import org.zefirdb.annotations.Nullable;
import org.zefirdb.exceptions.ZefirException;

public final class ZefirExceptionUtils {

  /**
   * Throws formatted SQLException with error code and message.
   *
   * @param errorCode Error code.
   * @param errorMessageBytes Error message.
   */
  public static void throwZefirException(int errorCode, byte[] errorMessageBytes)
      throws SQLException {
    String errorMessage = utf8ByteBufferToString(errorMessageBytes);
    throw buildZefirException(errorCode, errorMessage);
  }

  /**
   * Throws formatted SQLException with error code and message.
   *
   * @param errorCode Error code.
   * @param errorMessage Error message.
   */
  public static ZefirException buildZefirException(int errorCode, @Nullable String errorMessage)
      throws SQLException {
    ZefirDBErrorCode code = ZefirDBErrorCode.getErrorCode(errorCode);
    String msg;
    if (code == ZefirDBErrorCode.UNKNOWN_ERROR) {
      msg = String.format("%s:%s (%s)", code, errorCode, errorMessage);
    } else {
      msg = String.format("%s (%s)", code, errorMessage);
    }

    return new ZefirException(msg, code);
  }
}
