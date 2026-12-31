package org.zefirdb.core;

import static org.assertj.core.api.Assertions.assertThat;
import static org.junit.jupiter.api.Assertions.assertThrows;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.sql.SQLException;
import org.junit.jupiter.api.Test;
import org.zefirdb.TestUtils;

class ZefirConnectionTest {

  @Test
  void closing_connection_twice_frees_it_only_once() throws Exception {
    String dbPath = TestUtils.createTempFile();
    ZefirConnection conn = new ZefirConnection("jdbc:zefirdb:" + dbPath, dbPath);

    conn.close();
    conn.close();

    assertTrue(conn.isClosed());
  }

  @Test
  void prepare_after_close_throws_instead_of_touching_freed_memory() throws Exception {
    String dbPath = TestUtils.createTempFile();
    ZefirConnection conn = new ZefirConnection("jdbc:zefirdb:" + dbPath, dbPath);
    conn.close();

    assertThrows(SQLException.class, () -> conn.prepare("SELECT 1"));
  }

  @Test
  void statement_keeps_working_after_its_connection_is_closed() throws Exception {
    String dbPath = TestUtils.createTempFile();
    ZefirConnection conn = new ZefirConnection("jdbc:zefirdb:" + dbPath, dbPath);
    ZefirStatement stmt = conn.prepare("SELECT 1");
    conn.close();

    assertThat(stmt.execute()).isTrue();
    assertThat(stmt.getResultSet().get(1)).isEqualTo(1L);
    stmt.close();
  }
}
