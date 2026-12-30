package org.zefirdb.core;

import static org.assertj.core.api.Assertions.assertThat;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertThrows;

import java.io.File;
import java.lang.reflect.InvocationTargetException;
import java.lang.reflect.Method;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.nio.file.Path;
import java.sql.SQLException;
import java.util.Arrays;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;
import org.junit.jupiter.params.ParameterizedTest;
import org.junit.jupiter.params.provider.ValueSource;
import org.zefirdb.TestUtils;
import org.zefirdb.ZefirDBErrorCode;
import org.zefirdb.exceptions.ZefirException;

public class ZefirDBTest {

  @Test
  void db_should_open_and_close_normally() throws Exception {
    String dbPath = TestUtils.createTempFile();
    ZefirDB db = ZefirDB.create("jdbc:zefirdb" + dbPath, dbPath);

    db.close();

    assertFalse(db.isOpen());
  }

  @Test
  void close_twice_should_free_the_database_only_once() throws Exception {
    String dbPath = TestUtils.createTempFile();
    ZefirDB db = ZefirDB.create("jdbc:zefirdb:" + dbPath, dbPath);

    db.close();
    db.close();

    assertFalse(db.isOpen());
  }

  @Test
  void connect_after_close_should_throw_instead_of_touching_freed_memory() throws Exception {
    String dbPath = TestUtils.createTempFile();
    ZefirDB db = ZefirDB.create("jdbc:zefirdb:" + dbPath, dbPath);
    db.close();

    assertThrows(SQLException.class, db::connect);
    assertThrows(SQLException.class, () -> new ZefirConnection("jdbc:zefirdb:" + dbPath, db));
  }

  @Test
  void connection_should_keep_working_after_its_database_is_closed() throws Exception {
    String dbPath = TestUtils.createTempFile();
    ZefirDB db = ZefirDB.create("jdbc:zefirdb:" + dbPath, dbPath);
    ZefirConnection conn = new ZefirConnection("jdbc:zefirdb:" + dbPath, db);
    db.close();

    try (ZefirStatement stmt = conn.prepare("SELECT 1")) {
      assertThat(stmt.execute()).isTrue();
      assertThat(stmt.getResultSet().get(1)).isEqualTo(1L);
    }
    conn.close();
  }

  @Test
  void throwJavaException_should_throw_appropriate_java_exception() throws Exception {
    String dbPath = TestUtils.createTempFile();
    ZefirDB db = ZefirDB.create("jdbc:zefirdb:" + dbPath, dbPath);

    final int zefirdbExceptionCode = ZefirDBErrorCode.ZEFIRDB_ETC.code;
    try {
      db.throwJavaException(zefirdbExceptionCode);
    } catch (Exception e) {
      assertThat(e).isInstanceOf(ZefirException.class);
      ZefirException zefirdbException = (ZefirException) e;
      assertThat(zefirdbException.getResultCode().code).isEqualTo(zefirdbExceptionCode);
    }
  }

  @Test
  void db_should_open_with_encryption() throws Exception {
    String dbPath = TestUtils.createTempFile();
    String hexkey = "b1bbfda4f589dc9daaf004fe21111e00dc00c98237102f5c7002a5669fc76327";
    String wrongKey = "aaaaaaa4f589dc9daaf004fe21111e00dc00c98237102f5c7002a5669fc76327";

    // Create encrypted database
    ZefirDB db =
        ZefirDB.createWithEncryption(
            "jdbc:zefirdb:" + dbPath, dbPath, ZefirEncryptionCipher.AEGIS_256, hexkey);
    ZefirConnection conn = new ZefirConnection("jdbc:zefirdb:" + dbPath, db);

    ZefirStatement stmt = conn.prepare("CREATE TABLE t(x TEXT)");
    stmt.execute();
    stmt.close();

    stmt = conn.prepare("INSERT INTO t VALUES ('secret')");
    stmt.execute();
    stmt.close();

    stmt = conn.prepare("PRAGMA wal_checkpoint(truncate)");
    stmt.execute();
    stmt.close();

    conn.close();
    db.close();

    // Verify data is encrypted on disk
    byte[] content = Files.readAllBytes(new File(dbPath).toPath());
    assertThat(content.length).isGreaterThan(1024);
    String contentStr = new String(content);
    assertThat(contentStr).doesNotContain("secret");

    // Verify we can re-open with the same key
    ZefirDB db2 =
        ZefirDB.createWithEncryption(
            "jdbc:zefirdb:" + dbPath, dbPath, ZefirEncryptionCipher.AEGIS_256, hexkey);
    ZefirConnection conn2 = new ZefirConnection("jdbc:zefirdb:" + dbPath, db2);

    ZefirStatement stmt2 = conn2.prepare("SELECT * FROM t");
    boolean hasResult = stmt2.execute();
    assertThat(hasResult).isTrue();
    ZefirResultSet rs = stmt2.getResultSet();
    assertThat(rs.get(1)).isEqualTo("secret");
    stmt2.close();

    conn2.close();
    db2.close();

    // Verify opening with wrong key fails
    assertThrows(
        Exception.class,
        () -> {
          ZefirDB dbWrongKey =
              ZefirDB.createWithEncryption(
                  "jdbc:zefirdb:" + dbPath, dbPath, ZefirEncryptionCipher.AEGIS_256, wrongKey);
          ZefirConnection connWrongKey = new ZefirConnection("jdbc:zefirdb:" + dbPath, dbWrongKey);
          ZefirStatement stmtWrongKey = connWrongKey.prepare("SELECT * FROM t");
          stmtWrongKey.execute();
        });

    // Verify opening without encryption fails
    assertThrows(
        Exception.class,
        () -> {
          ZefirDB dbNoEncryption = ZefirDB.create("jdbc:zefirdb:" + dbPath, dbPath);
          ZefirConnection connNoEncryption =
              new ZefirConnection("jdbc:zefirdb:" + dbPath, dbNoEncryption);
          ZefirStatement stmtNoEncryption = connNoEncryption.prepare("SELECT * FROM t");
          stmtNoEncryption.execute();
        });
  }

  @Test
  void createWithEncryption_should_reject_cipher_without_key(@TempDir Path dir) {
    String dbPath = dir.resolve("cipher-without-key.db").toString();

    SQLException e =
        assertThrows(
            SQLException.class,
            () ->
                ZefirDB.createWithEncryption(
                    "jdbc:zefirdb:" + dbPath, dbPath, ZefirEncryptionCipher.AEGIS_256, null));

    assertThat(e.getMessage()).contains("encryption key is required");
    assertThat(new File(dbPath)).doesNotExist();
  }

  @Test
  void createWithEncryption_should_reject_key_without_cipher(@TempDir Path dir) {
    String dbPath = dir.resolve("key-without-cipher.db").toString();
    String hexkey = "b1bbfda4f589dc9daaf004fe21111e00dc00c98237102f5c7002a5669fc76327";

    SQLException e =
        assertThrows(
            SQLException.class,
            () -> ZefirDB.createWithEncryption("jdbc:zefirdb:" + dbPath, dbPath, null, hexkey));

    assertThat(e.getMessage()).contains("encryption cipher is required");
    assertThat(new File(dbPath)).doesNotExist();
  }

  // The native code rejects these keys before it creates the database file.
  @ParameterizedTest
  @ValueSource(strings = {"", "   ", "zz", "000102030405060708090a0b0c0d0e0f"})
  void createWithEncryption_should_reject_cipher_with_invalid_key(
      String hexkey, @TempDir Path dir) {
    String dbPath = dir.resolve("cipher-with-invalid-key.db").toString();

    assertThrows(
        SQLException.class,
        () ->
            ZefirDB.createWithEncryption(
                "jdbc:zefirdb:" + dbPath, dbPath, ZefirEncryptionCipher.AEGIS_256, hexkey));

    assertThat(new File(dbPath)).doesNotExist();
  }

  @Test
  void createWithEncryption_without_cipher_and_key_should_open_plaintext_db(@TempDir Path dir)
      throws Exception {
    Path path = dir.resolve("plaintext.db");
    String dbPath = path.toString();

    ZefirDB db = ZefirDB.createWithEncryption("jdbc:zefirdb:" + dbPath, dbPath, null, null);
    ZefirConnection conn = new ZefirConnection("jdbc:zefirdb:" + dbPath, db);
    for (String sql : new String[] {"CREATE TABLE t(x TEXT)", "PRAGMA wal_checkpoint(truncate)"}) {
      try (ZefirStatement stmt = conn.prepare(sql)) {
        stmt.execute();
      }
    }
    conn.close();
    db.close();

    byte[] header = Arrays.copyOf(Files.readAllBytes(path), 16);
    assertThat(new String(header, StandardCharsets.US_ASCII)).isEqualTo("SQLite format 3\0");
  }

  // ZefirDB checks the pair before it calls the native open. This test calls the private native
  // open directly, so that the check in the native code is tested too.
  @Test
  void native_open_should_reject_half_of_an_encryption_configuration(@TempDir Path dir)
      throws Exception {
    String otherPath = dir.resolve("other.db").toString();
    String dbPath = dir.resolve("native-half.db").toString();
    String hexkey = "b1bbfda4f589dc9daaf004fe21111e00dc00c98237102f5c7002a5669fc76327";
    ZefirDB db = ZefirDB.create("jdbc:zefirdb:" + otherPath, otherPath);
    Method open =
        ZefirDB.class.getDeclaredMethod(
            "openWithEncryptionUtf8", byte[].class, int.class, String.class, String.class);
    open.setAccessible(true);
    byte[] path = dbPath.getBytes(StandardCharsets.UTF_8);

    for (String[] pair : new String[][] {{"aegis256", null}, {null, hexkey}}) {
      InvocationTargetException e =
          assertThrows(
              InvocationTargetException.class, () -> open.invoke(db, path, 0, pair[0], pair[1]));
      assertThat(e.getCause()).isInstanceOf(SQLException.class);
      assertThat(e.getCause().getMessage()).contains("must both be set");
      assertThat(new File(dbPath)).doesNotExist();
    }
    db.close();
  }
}
