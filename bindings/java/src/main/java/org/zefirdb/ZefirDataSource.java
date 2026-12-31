package org.zefirdb;

import java.io.PrintWriter;
import java.sql.Connection;
import java.sql.SQLException;
import java.sql.SQLFeatureNotSupportedException;
import java.util.Properties;
import java.util.logging.Logger;
import javax.sql.DataSource;
import org.zefirdb.annotations.Nullable;
import org.zefirdb.annotations.SkipNullableCheck;

/** Provides {@link DataSource} API for configuring ZefirDB database connection. */
public final class ZefirDataSource implements DataSource {

  private final ZefirConfig zefirdbConfig;
  private final String url;

  /**
   * Creates a datasource based on the provided configuration.
   *
   * @param zefirdbConfig The configuration for the datasource.
   */
  public ZefirDataSource(ZefirConfig zefirdbConfig, String url) {
    this.zefirdbConfig = zefirdbConfig;
    this.url = url;
  }

  @Override
  @Nullable
  public Connection getConnection() throws SQLException {
    return getConnection(null, null);
  }

  @Override
  @Nullable
  public Connection getConnection(@Nullable String username, @Nullable String password)
      throws SQLException {
    Properties properties = zefirdbConfig.toProperties();
    if (username != null) properties.put("user", username);
    if (password != null) properties.put("pass", password);
    return JDBC.createConnection(url, properties);
  }

  @Override
  @SkipNullableCheck
  public PrintWriter getLogWriter() throws SQLException {
    // TODO
    return null;
  }

  @Override
  public void setLogWriter(PrintWriter out) throws SQLException {
    // TODO
  }

  @Override
  public void setLoginTimeout(int seconds) throws SQLException {
    // TODO
  }

  @Override
  public int getLoginTimeout() throws SQLException {
    // TODO
    return 0;
  }

  @Override
  @SkipNullableCheck
  public Logger getParentLogger() throws SQLFeatureNotSupportedException {
    // TODO
    return null;
  }

  @Override
  @SkipNullableCheck
  public <T> T unwrap(Class<T> iface) throws SQLException {
    // TODO
    return null;
  }

  @Override
  public boolean isWrapperFor(Class<?> iface) throws SQLException {
    // TODO
    return false;
  }
}
