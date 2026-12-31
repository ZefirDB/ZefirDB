package org.zefirdb.core;

import java.io.IOException;
import java.io.InputStream;
import java.util.Properties;
import org.zefirdb.jdbc4.JDBC4DatabaseMetaData;
import org.zefirdb.utils.Logger;
import org.zefirdb.utils.LoggerFactory;

public class ZefirPropertiesHolder {

  private static final Logger logger = LoggerFactory.getLogger(ZefirPropertiesHolder.class);

  private static String driverName = "";
  private static String driverVersion = "";

  static {
    try (InputStream zefirdbJdbcPropStream =
        JDBC4DatabaseMetaData.class
            .getClassLoader()
            .getResourceAsStream("zefirdb-jdbc.properties"); ) {
      if (zefirdbJdbcPropStream == null) {
        throw new IOException("Cannot load zefirdb-jdbc.properties from jar");
      }

      final Properties properties = new Properties();
      properties.load(zefirdbJdbcPropStream);
      driverName = properties.getProperty("driverName");
      driverVersion = properties.getProperty("driverVersion");
    } catch (IOException e) {
      logger.error("Failed to load driverName and driverVersion");
    }
  }

  public static String getDriverName() {
    return driverName;
  }

  public static String getDriverVersion() {
    return driverVersion;
  }
}
