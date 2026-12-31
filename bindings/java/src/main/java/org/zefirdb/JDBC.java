package org.zefirdb;

import java.sql.*;
import java.util.Locale;
import java.util.Properties;
import org.zefirdb.annotations.Nullable;
import org.zefirdb.annotations.SkipNullableCheck;
import org.zefirdb.core.ZefirPropertiesHolder;
import org.zefirdb.jdbc4.JDBC4Connection;
import org.zefirdb.utils.Logger;
import org.zefirdb.utils.LoggerFactory;

/** ZefirDB JDBC driver implementation. */
public final class JDBC implements Driver {

  private static final Logger logger = LoggerFactory.getLogger(JDBC.class);

  private static final String VALID_URL_PREFIX = "jdbc:zefirdb:";

  static {
    try {
      DriverManager.registerDriver(new JDBC());
    } catch (Exception e) {
      logger.error("Failed to register driver", e);
    }
  }

  /**
   * Creates a new ZefirDB JDBC connection.
   *
   * @param url the database URL
   * @param properties connection properties
   * @return a new connection instance, or null if the URL is not valid
   * @throws SQLException if a database access error occurs
   */
  @Nullable
  public static JDBC4Connection createConnection(String url, Properties properties)
      throws SQLException {
    if (!isValidURL(url)) return null;

    url = url.trim();
    return new JDBC4Connection(url, extractAddress(url), properties);
  }

  private static boolean isValidURL(String url) {
    return (url != null && url.toLowerCase(Locale.ROOT).startsWith(VALID_URL_PREFIX));
  }

  private static String extractAddress(String url) {
    return url.substring(VALID_URL_PREFIX.length());
  }

  @Nullable
  @Override
  public Connection connect(String url, Properties info) throws SQLException {
    return createConnection(url, info);
  }

  @Override
  public boolean acceptsURL(String url) throws SQLException {
    return isValidURL(url);
  }

  @Override
  public DriverPropertyInfo[] getPropertyInfo(String url, Properties info) throws SQLException {
    return ZefirConfig.getDriverPropertyInfo();
  }

  @Override
  public int getMajorVersion() {
    return Integer.parseInt(ZefirPropertiesHolder.getDriverVersion().split("\\.")[0]);
  }

  @Override
  public int getMinorVersion() {
    return Integer.parseInt(ZefirPropertiesHolder.getDriverVersion().split("\\.")[1]);
  }

  @Override
  public boolean jdbcCompliant() {
    return false;
  }

  @Override
  @SkipNullableCheck
  public java.util.logging.Logger getParentLogger() throws SQLFeatureNotSupportedException {
    // TODO
    return null;
  }
}
